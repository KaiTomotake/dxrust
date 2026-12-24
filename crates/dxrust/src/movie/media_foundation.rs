//! Media Foundationによる、動画ファイルの復号。

use std::{ffi::c_void, ptr::NonNull, sync::OnceLock};

use dxrust_core::{BaseImage, ColorData, FileRead, MAX_CHANNELS};
use windows::{
    Win32::{
        Foundation::E_OUTOFMEMORY,
        Media::MediaFoundation::{
            IMF2DBuffer,
            IMFAttributes,
            IMFByteStream,
            IMFMediaBuffer,
            IMFMediaType,
            IMFSample,
            IMFSourceReader,
            MF_BYTESTREAM_ORIGIN_NAME,
            MF_E_END_OF_STREAM,
            MF_E_INVALIDMEDIATYPE,
            MF_E_INVALIDSTREAMNUMBER,
            MF_MT_AUDIO_CHANNEL_MASK,
            MF_MT_AUDIO_NUM_CHANNELS,
            MF_MT_AUDIO_SAMPLES_PER_SECOND,
            MF_MT_DEFAULT_STRIDE,
            MF_MT_FRAME_RATE,
            MF_MT_FRAME_SIZE,
            MF_MT_MAJOR_TYPE,
            MF_MT_MINIMUM_DISPLAY_APERTURE,
            MF_MT_SUBTYPE,
            MF_PD_DURATION,
            MF_SOURCE_READER_ALL_STREAMS,
            MF_SOURCE_READER_CONSTANTS,
            MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
            MF_SOURCE_READER_FIRST_AUDIO_STREAM,
            MF_SOURCE_READER_FIRST_VIDEO_STREAM,
            MF_SOURCE_READER_MEDIASOURCE,
            MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
            MF_SOURCE_READERF_ENDOFSTREAM,
            MF_VERSION,
            MFAudioFormat_Float,
            MFMediaType_Audio,
            MFMediaType_Video,
            MFSTARTUP_LITE,
            MFVideoArea,
            MFVideoFormat_ARGB32,
            MFVideoFormat_RGB32,
        },
        System::{
            Com::StructuredStorage::PROPVARIANT,
            LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        },
    },
    core::{GUID, HRESULT, HSTRING, Interface as _, PCSTR, PCWSTR, s, w},
};

use super::{
    MovieError,
    decoder::{MovieDecoder, MovieInfo},
    stream::{StreamFailure, create_stream},
    timeline::FrameRate,
};
use crate::error::{OsError, OsResultExt as _, required};

type StartupFn = unsafe extern "system" fn(u32, u32) -> HRESULT;
type ShutdownFn = unsafe extern "system" fn() -> HRESULT;
type CreateAttributesFn = unsafe extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT;
type CreateMediaTypeFn = unsafe extern "system" fn(*mut Option<IMFMediaType>) -> HRESULT;
type CreateByteStreamFn =
    unsafe extern "system" fn(*mut c_void, *mut Option<IMFByteStream>) -> HRESULT;
type CreateReaderFn =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *mut Option<IMFSourceReader>) -> HRESULT;

/// Media Foundationの関数。この機能がないWindowsでも起動できるように、使うときに読み込む。
#[derive(Clone, Copy)]
struct Functions {
    startup: StartupFn,
    shutdown: ShutdownFn,
    create_attributes: CreateAttributesFn,
    create_media_type: CreateMediaTypeFn,
    create_byte_stream: CreateByteStreamFn,
    create_reader: CreateReaderFn,
}

/// DLLの関数を探す。
///
/// # Safety
///
/// `F`は関数ポインターの型で、`name`の関数の引数と戻り値に合わなければならない。`name`は終端付きの文字列とする。
unsafe fn load<F: Copy>(library: PCWSTR, name: PCSTR) -> Result<F, OsError> {
    const { assert!(size_of::<F>() == size_of::<unsafe extern "system" fn() -> isize>()) };
    // SAFETY: OSに含まれるDLLを、システムのフォルダーだけから探す。Media Foundationの内部のスレッドが
    // 残っていても安全なように、解放しない。
    let library = unsafe { LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .os("LoadLibraryExW")?;
    // SAFETY: `library`は読み込み済みで、`name`は終端付きの文字列である。
    let function =
        unsafe { GetProcAddress(library, name) }.ok_or_else(|| OsError::last("GetProcAddress"))?;
    // SAFETY: 呼び出し側の約束により、`F`はこの関数の型である。大きさが等しいことは、上で確かめている。
    Ok(unsafe { std::mem::transmute_copy(&function) })
}

impl Functions {
    fn get() -> Result<Self, OsError> {
        static FUNCTIONS: OnceLock<Functions> = OnceLock::new();
        if let Some(functions) = FUNCTIONS.get() {
            return Ok(*functions);
        }
        let platform = w!("mfplat.dll");
        // SAFETY: どの型も、`mfapi.h`と`mfreadwrite.h`の宣言に合わせてある。
        // `Option<T>`は、インターフェイスのポインターと同じ表現である。
        let functions = unsafe {
            Self {
                startup: load(platform, s!("MFStartup"))?,
                shutdown: load(platform, s!("MFShutdown"))?,
                create_attributes: load(platform, s!("MFCreateAttributes"))?,
                create_media_type: load(platform, s!("MFCreateMediaType"))?,
                create_byte_stream: load(platform, s!("MFCreateMFByteStreamOnStream"))?,
                create_reader: load(
                    w!("mfreadwrite.dll"),
                    s!("MFCreateSourceReaderFromByteStream"),
                )?,
            }
        };
        Ok(*FUNCTIONS.get_or_init(|| functions))
    }
}

/// Media Foundationを使える状態を保つ値。
struct Platform(Functions);

impl Platform {
    fn start() -> Result<Self, OsError> {
        let functions = Functions::get()?;
        // SAFETY: 前提条件はない。成功時は、`Drop`で1回だけ終了する。
        unsafe { (functions.startup)(MF_VERSION, MFSTARTUP_LITE) }
            .ok()
            .os("MFStartup")?;
        Ok(Self(functions))
    }

    fn attributes(&self) -> Result<IMFAttributes, OsError> {
        let mut attributes = None;
        // SAFETY: `attributes`は書き込み可能である。
        unsafe { (self.0.create_attributes)(&mut attributes, 1) }
            .ok()
            .os("MFCreateAttributes")?;
        required(attributes, "MFCreateAttributes")
    }

    /// 復号した結果として求める形式を作る。
    fn media_type(&self, major: &GUID, subtype: &GUID) -> Result<IMFMediaType, OsError> {
        let mut media_type = None;
        // SAFETY: `media_type`は書き込み可能である。
        unsafe { (self.0.create_media_type)(&mut media_type) }
            .ok()
            .os("MFCreateMediaType")?;
        let media_type = required(media_type, "MFCreateMediaType")?;
        // SAFETY: 渡す参照は、どれも有効である。
        unsafe {
            media_type
                .SetGUID(&MF_MT_MAJOR_TYPE, major)
                .and_then(|()| media_type.SetGUID(&MF_MT_SUBTYPE, subtype))
        }
        .os("SetGUID")?;
        Ok(media_type)
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        // SAFETY: `start`の成功と1対1で対応する。オブジェクトを持つ値は、この値より先に解放する。
        let _ = unsafe { (self.0.shutdown)() };
    }
}

/// 1つのストリームだけを読むリーダー。
struct Reader {
    // フィールドは宣言順に破棄される。オブジェクトを、Media Foundationの終了より先に解放する。
    reader: IMFSourceReader,
    platform: Platform,
    stream: u32,
    failure: StreamFailure,
}

/// 読んだ標本。
struct Sample {
    /// ファイルに書かれた時刻(100ナノ秒)。
    timestamp: i64,
    sample: IMFSample,
    /// この標本から、形式が変わったか。
    format_changed: bool,
}

impl Reader {
    /// `stream`がなければ`None`を返す。
    fn open(
        file: FileRead,
        name: Option<&str>,
        stream: MF_SOURCE_READER_CONSTANTS,
    ) -> Result<Option<Self>, MovieError> {
        let platform = Platform::start().map_err(MovieError::Unavailable)?;
        let failure = StreamFailure::default();
        let reader = Self::create(&platform, file, name, &failure);
        failure.resume_panic();
        let reader = Self {
            reader: reader.map_err(MovieError::Open)?,
            platform,
            stream: stream.0 as u32,
            failure,
        };
        // SAFETY: ストリームの番号は、どれも文書で定められた値である。
        let result = unsafe {
            reader
                .reader
                .SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)
                .and_then(|()| reader.reader.SetStreamSelection(reader.stream, true))
        };
        match result {
            Err(error) if error.code() == MF_E_INVALIDSTREAMNUMBER => Ok(None),
            result => {
                result.os("SetStreamSelection").map_err(MovieError::Open)?;
                Ok(Some(reader))
            }
        }
    }

    fn create(
        platform: &Platform,
        file: FileRead,
        name: Option<&str>,
        failure: &StreamFailure,
    ) -> Result<IMFSourceReader, OsError> {
        let stream = create_stream(file, failure.clone());
        let mut bytes = None;
        // SAFETY: `stream`は有効なストリームで、`bytes`は書き込み可能である。
        unsafe { (platform.0.create_byte_stream)(stream.as_raw(), &mut bytes) }
            .ok()
            .os("MFCreateMFByteStreamOnStream")?;
        let bytes = required(bytes, "MFCreateMFByteStreamOnStream")?;
        // 中身から形式が分からないときに、拡張子で判定できるようにする。名前がなくても、中身だけで判定できる。
        if let (Some(name), Ok(attributes)) = (name, bytes.cast::<IMFAttributes>()) {
            // SAFETY: 文字列は、呼び出しの間有効である。
            unsafe { attributes.SetString(&MF_BYTESTREAM_ORIGIN_NAME, &HSTRING::from(name)) }
                .os("SetString")?;
        }
        let attributes = platform.attributes()?;
        // SAFETY: 渡す参照は有効である。
        unsafe { attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1) }
            .os("SetUINT32")?;
        let mut reader = None;
        // SAFETY: `bytes`と`attributes`は有効で、`reader`は書き込み可能である。
        unsafe { (platform.0.create_reader)(bytes.as_raw(), attributes.as_raw(), &mut reader) }
            .ok()
            .os("MFCreateSourceReaderFromByteStream")?;
        required(reader, "MFCreateSourceReaderFromByteStream")
    }

    /// ファイルに記録された形式。
    fn native_type(&self) -> Result<IMFMediaType, OsError> {
        // SAFETY: ストリームの番号は有効である。
        unsafe { self.reader.GetNativeMediaType(self.stream, 0) }.os("GetNativeMediaType")
    }

    /// 復号した結果の形式。
    fn current_type(&self) -> Result<IMFMediaType, OsError> {
        // SAFETY: ストリームの番号は有効である。
        unsafe { self.reader.GetCurrentMediaType(self.stream) }.os("GetCurrentMediaType")
    }

    fn set_type(&self, major: &GUID, subtype: &GUID) -> Result<(), OsError> {
        let media_type = self.platform.media_type(major, subtype)?;
        // SAFETY: ストリームの番号と形式は有効である。
        let result = unsafe {
            self.reader
                .SetCurrentMediaType(self.stream, None, &media_type)
        };
        self.failure.resume_panic();
        result.os("SetCurrentMediaType")
    }

    /// 動画全体の長さ(100ナノ秒)。
    fn duration(&self) -> Result<u64, OsError> {
        let stream = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
        // SAFETY: 渡す参照は有効である。
        unsafe {
            self.reader
                .GetPresentationAttribute(stream, &MF_PD_DURATION)
        }
        .and_then(|value| u64::try_from(&value))
        .os("GetPresentationAttribute")
    }

    /// 次の標本を読む。終わりに達していれば`None`を返す。
    fn read(&self) -> Result<Option<Sample>, OsError> {
        let mut format_changed = false;
        loop {
            let mut flags = 0;
            let mut timestamp = 0;
            let mut sample = None;
            // SAFETY: ストリームの番号は有効で、渡すポインターはどれも書き込み可能である。
            let result = unsafe {
                self.reader.ReadSample(
                    self.stream,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut timestamp),
                    Some(&mut sample),
                )
            };
            self.failure.resume_panic();
            if let Err(error) = result.os("ReadSample") {
                return Err(self.failure.error().unwrap_or(error));
            }
            let is_set = |flag: i32| flags & flag as u32 != 0;
            format_changed |= is_set(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0);
            if let Some(sample) = sample {
                return Ok(Some(Sample {
                    timestamp,
                    sample,
                    format_changed,
                }));
            }
            if is_set(MF_SOURCE_READERF_ENDOFSTREAM.0) {
                // ファイルの終わりではなく、読み込みの失敗のことがある。
                return self.failure.error().map_or(Ok(None), Err);
            }
        }
    }

    /// `time`(100ナノ秒)か、それより前の、復号を始められる位置に移る。
    fn seek(&self, time: u64) -> Result<(), OsError> {
        let position = PROPVARIANT::from(i64::try_from(time).unwrap_or(i64::MAX));
        self.failure.clear_error();
        // SAFETY: 渡す参照は有効である。時刻の形式のヌルのGUIDは、100ナノ秒の単位を表す。
        let result = unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &position) };
        self.failure.resume_panic();
        result.os("SetCurrentPosition")
    }
}

/// 2つの値をまとめた属性を読む。
fn pair(attributes: &IMFMediaType, key: &GUID) -> windows::core::Result<(u32, u32)> {
    // SAFETY: 渡す参照は有効である。
    let value = unsafe { attributes.GetUINT64(key) }?;
    Ok(((value >> 32) as u32, value as u32))
}

fn number(attributes: &IMFMediaType, key: &GUID) -> windows::core::Result<u32> {
    // SAFETY: 渡す参照は有効である。
    unsafe { attributes.GetUINT32(key) }
}

/// 復号した画像の並び方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layout {
    /// 余白を含む大きさ。
    coded: (u32, u32),
    /// 表示する範囲の、左上の位置と大きさ。
    offset: (u32, u32),
    size: (u32, u32),
    /// 隙間なく並べたときに、下の行から並ぶか。
    bottom_up: bool,
}

impl Layout {
    fn new(media_type: &IMFMediaType) -> Result<Self, OsError> {
        let coded = pair(media_type, &MF_MT_FRAME_SIZE).os("GetUINT64")?;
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
        Ok(Self {
            bottom_up: stride < 0,
            ..Self::with_area(coded, area)
        })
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
            bottom_up: false,
        }
    }
}

/// ロックした、復号した画像のメモリ。破棄すると、ロックを解く。
struct Pixels<'a> {
    /// 一番上の行の先頭。
    top: NonNull<u8>,
    /// ある行の先頭から、1つ下の行の先頭までのバイト数。下の行から並んでいれば負になる。
    pitch: isize,
    buffer: &'a Buffer,
}

/// 復号した画像のバッファ。
enum Buffer {
    TwoDimensional(IMF2DBuffer),
    /// 隙間なく並ぶ。
    Linear(IMFMediaBuffer),
}

impl Buffer {
    /// `layout`の画像を入れたバッファを、画素を読めるようにロックする。
    fn lock(&self, layout: Layout) -> Result<Pixels<'_>, OsError> {
        let mut data = std::ptr::null_mut();
        let row = layout.coded.0 as usize * 4;
        let height = layout.coded.1 as usize;
        match self {
            Self::TwoDimensional(buffer) => {
                let mut pitch = 0;
                // SAFETY: 渡すポインターは書き込み可能である。
                unsafe { buffer.Lock2D(&mut data, &mut pitch) }.os("Lock2D")?;
                let pixels = Pixels {
                    top: required(NonNull::new(data), "Lock2D")?,
                    pitch: pitch as isize,
                    buffer: self,
                };
                // SAFETY: 前提条件はない。
                let len = unsafe { buffer.GetContiguousLength() }.os("GetContiguousLength")?;
                if pixels.pitch.unsigned_abs() < row || (len as usize) < row * height {
                    return Err(OsError::new("Lock2D", MF_E_INVALIDMEDIATYPE));
                }
                Ok(pixels)
            }
            Self::Linear(buffer) => {
                let mut len = 0;
                // SAFETY: 渡すポインターは書き込み可能である。
                unsafe { buffer.Lock(&mut data, None, Some(&mut len)) }.os("Lock")?;
                let mut pixels = Pixels {
                    top: required(NonNull::new(data), "Lock")?,
                    pitch: row as isize,
                    buffer: self,
                };
                if height == 0 || (len as usize) < row * height {
                    return Err(OsError::new("Lock", MF_E_INVALIDMEDIATYPE));
                }
                if layout.bottom_up {
                    // SAFETY: 最後の行の先頭は、上で確かめた長さの中にある。
                    pixels.top = unsafe { pixels.top.add(row * (height - 1)) };
                    pixels.pitch = -pixels.pitch;
                }
                Ok(pixels)
            }
        }
    }
}

impl Drop for Pixels<'_> {
    fn drop(&mut self) {
        // 失敗しても、できることはない。
        // SAFETY: `lock`で成功したロックと1対1で対応する。
        let _ = unsafe {
            match self.buffer {
                Buffer::TwoDimensional(buffer) => buffer.Unlock2D(),
                Buffer::Linear(buffer) => buffer.Unlock(),
            }
        };
    }
}

/// 次に表示する標本。
struct Pending {
    frame: u64,
    sample: IMFSample,
    layout: Layout,
}

/// 動画ファイルの映像の復号。
pub(super) struct VideoDecoder {
    reader: Reader,
    info: MovieInfo,
    layout: Layout,
    /// 画素の4バイト目をアルファとして使うか。
    alpha: bool,
    /// 先に読んだ標本。表示する時刻になるまで残す。
    pending: Option<Pending>,
    /// 開いた後か、位置を変えた後に、まだ画像を返していない。
    fresh: bool,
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
        let reader = Reader::open(file, name, MF_SOURCE_READER_FIRST_VIDEO_STREAM)?
            .ok_or(MovieError::NoVideoStream)?;
        let mut decoder = Self::with_reader(reader, keep_alpha).map_err(MovieError::Open)?;
        // 復号して初めて、表示する範囲が分かる形式がある。
        decoder.fill().map_err(MovieError::Open)?;
        let pending = decoder.pending.as_ref();
        decoder.info.size = pending
            .ok_or_else(|| MovieError::Open(OsError::new("ReadSample", MF_E_END_OF_STREAM)))?
            .layout
            .size;
        Ok(decoder)
    }

    fn with_reader(reader: Reader, keep_alpha: bool) -> Result<Self, OsError> {
        let native = reader.native_type()?;
        // SAFETY: 渡す参照は有効である。
        let subtype = unsafe { native.GetGUID(&MF_MT_SUBTYPE) }.os("GetGUID")?;
        let has_fourth_byte = [MFVideoFormat_RGB32, MFVideoFormat_ARGB32].contains(&subtype);
        let alpha = keep_alpha && has_fourth_byte;
        // 記録されたままの形式を求めれば、4バイト目が変わらない。
        let output = if alpha { subtype } else { MFVideoFormat_RGB32 };
        reader.set_type(&MFMediaType_Video, &output)?;
        let layout = Layout::new(&reader.current_type()?)?;
        let (numerator, denominator) = pair(&native, &MF_MT_FRAME_RATE).unwrap_or_default();
        let rate = FrameRate::new(numerator, denominator);
        let duration = reader.duration()?;
        Ok(Self {
            info: MovieInfo {
                size: layout.size,
                rate,
                total_frames: rate.total_frames(duration),
                has_alpha: alpha,
            },
            reader,
            layout,
            alpha,
            pending: None,
            fresh: true,
        })
    }

    /// 先に読んだ標本がなければ、次の標本を読む。
    fn fill(&mut self) -> Result<(), OsError> {
        if self.pending.is_none()
            && let Some(sample) = self.reader.read()?
        {
            if sample.format_changed {
                self.layout = Layout::new(&self.reader.current_type()?)?;
            }
            self.pending = Some(Pending {
                frame: self.info.rate.frame_of_timestamp(sample.timestamp),
                sample: sample.sample,
                layout: self.layout,
            });
        }
        Ok(())
    }

    fn image(&self, pending: &Pending) -> Result<BaseImage, OsError> {
        // SAFETY: 前提条件はない。
        let count = unsafe { pending.sample.GetBufferCount() }.os("GetBufferCount")?;
        // SAFETY: 前提条件はない。番号は、バッファの数より小さい。
        let buffer = unsafe {
            if count == 1 {
                pending.sample.GetBufferByIndex(0).os("GetBufferByIndex")
            } else {
                (pending.sample.ConvertToContiguousBuffer()).os("ConvertToContiguousBuffer")
            }
        }?;
        let buffer = match buffer.cast() {
            Ok(buffer) => Buffer::TwoDimensional(buffer),
            Err(_) => Buffer::Linear(buffer),
        };
        let layout = pending.layout;
        let pixels = buffer.lock(layout)?;

        let (width, height) = self.info.size;
        let pitch = width as usize * 4;
        // 途中で大きさが変わったときは、左上を合わせ、足りない部分を黒にする。
        let row_len = layout.size.0.min(width) as usize * 4;
        let mut data = Vec::new();
        data.try_reserve_exact(pitch * height as usize)
            .map_err(|_| OsError::new("画像のメモリの確保", E_OUTOFMEMORY))?;
        for y in 0..layout.size.1.min(height) {
            let line = (layout.offset.1 + y) as isize * pixels.pitch;
            let offset = line + layout.offset.0 as isize * 4;
            // SAFETY: `lock`で、`layout.coded`の画像の全体が入っていることを確かめた。表示する範囲は、
            // その内側にある。ロックは`pixels`が破棄されるまで続く。
            let row =
                unsafe { std::slice::from_raw_parts(pixels.top.as_ptr().offset(offset), row_len) };
            data.extend_from_slice(row);
            data.resize((y as usize + 1) * pitch, 0);
        }
        data.resize(pitch * height as usize, 0);
        let color_data = if self.alpha {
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

impl MovieDecoder for VideoDecoder {
    fn info(&self) -> MovieInfo {
        self.info
    }

    fn seek(&mut self, frame: u64) -> Result<(), OsError> {
        self.pending = None;
        self.fresh = true;
        self.reader.seek(self.info.rate.time_of(frame))
    }

    fn read(&mut self, frame: u64) -> Result<Option<BaseImage>, OsError> {
        let mut shown = None;
        loop {
            self.fill()?;
            let wanted = |pending: &mut Pending| pending.frame <= frame || self.fresh;
            let Some(pending) = self.pending.take_if(wanted) else {
                break;
            };
            self.fresh = false;
            shown = Some(pending);
        }
        shown.map(|pending| self.image(&pending)).transpose()
    }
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
    reader: Reader,
    pub(super) samples_per_sec: u32,
    pub(super) channels: u16,
    pub(super) channel_mask: u32,
}

impl AudioDecoder {
    /// 音声がなければ`None`を返す。
    pub(super) fn open(file: FileRead, name: Option<&str>) -> Result<Option<Self>, MovieError> {
        Reader::open(file, name, MF_SOURCE_READER_FIRST_AUDIO_STREAM)?
            .map(Self::with_reader)
            .transpose()
            .map_err(MovieError::Open)
    }

    fn with_reader(reader: Reader) -> Result<Self, OsError> {
        reader.set_type(&MFMediaType_Audio, &MFAudioFormat_Float)?;
        let media_type = reader.current_type()?;
        let samples_per_sec =
            number(&media_type, &MF_MT_AUDIO_SAMPLES_PER_SECOND).os("GetUINT32")?;
        let channels = number(&media_type, &MF_MT_AUDIO_NUM_CHANNELS).os("GetUINT32")?;
        let channel_mask = number(&media_type, &MF_MT_AUDIO_CHANNEL_MASK).unwrap_or(0);
        if samples_per_sec == 0 || !(1..=MAX_CHANNELS as u32).contains(&channels) {
            return Err(OsError::new("音声の形式の取得", MF_E_INVALIDMEDIATYPE));
        }
        Ok(Self {
            reader,
            samples_per_sec,
            channels: channels as u16,
            channel_mask,
        })
    }

    /// `time`(100ナノ秒)か、それより前の位置に移る。
    pub(super) fn seek(&self, time: u64) -> Result<(), OsError> {
        self.reader.seek(time)
    }

    /// 続きの標本を返す。終わりに達していれば`None`を返す。
    pub(super) fn read(&self) -> Result<Option<AudioChunk>, OsError> {
        let Some(sample) = self.reader.read()? else {
            return Ok(None);
        };
        // SAFETY: 前提条件はない。
        let buffer =
            unsafe { sample.sample.ConvertToContiguousBuffer() }.os("ConvertToContiguousBuffer")?;
        let mut data = std::ptr::null_mut();
        let mut len = 0;
        // SAFETY: 渡すポインターは書き込み可能である。
        unsafe { buffer.Lock(&mut data, None, Some(&mut len)) }.os("Lock")?;
        let samples = if data.is_null() {
            Vec::new()
        } else {
            // SAFETY: ロックしている間、`data`は`len`バイトの読み取り可能な領域である。
            let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
            let (samples, _) = bytes.as_chunks::<4>();
            let mut samples: Vec<_> = samples.iter().copied().map(f32::from_le_bytes).collect();
            samples.truncate(samples.len() - samples.len() % usize::from(self.channels));
            samples
        };
        // SAFETY: 上で成功したロックと対応する。`bytes`は、もう使わない。
        unsafe { buffer.Unlock() }.os("Unlock")?;
        Ok(Some(AudioChunk {
            timestamp: sample.timestamp,
            samples,
        }))
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::{Foundation::SIZE, Media::MediaFoundation::MFOffset};

    use super::*;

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
    fn ないdllと関数をエラーにする() {
        // SAFETY: どちらも見つからないため、型は使われない。
        let library = unsafe { load::<ShutdownFn>(w!("dxrust_missing.dll"), s!("MFShutdown")) };
        // HRESULT_FROM_WIN32(ERROR_MOD_NOT_FOUND)
        assert_eq!(library.unwrap_err().code() as u32, 0x8007_007E);
        // SAFETY: 同上。
        let function = unsafe { load::<ShutdownFn>(w!("kernel32.dll"), s!("MFShutdown")) };
        // HRESULT_FROM_WIN32(ERROR_PROC_NOT_FOUND)
        assert_eq!(function.unwrap_err().code() as u32, 0x8007_007F);
    }
}
