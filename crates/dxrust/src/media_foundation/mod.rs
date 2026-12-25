//! Media Foundationによるファイルの読み取りのうち、動画と音で共通の部分。

mod stream;

use std::{ffi::c_void, ops::Deref, sync::OnceLock};

use dxrust_core::FileIoError;
use windows::{
    Win32::{
        Foundation::E_FAIL,
        Media::MediaFoundation::{
            IMFAttributes,
            IMFByteStream,
            IMFMediaBuffer,
            IMFMediaType,
            IMFSample,
            IMFSourceReader,
            MF_BYTESTREAM_ORIGIN_NAME,
            MF_E_INVALIDSTREAMNUMBER,
            MF_MT_MAJOR_TYPE,
            MF_MT_SUBTYPE,
            MF_PD_DURATION,
            MF_SOURCE_READER_ALL_STREAMS,
            MF_SOURCE_READER_CONSTANTS,
            MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
            MF_SOURCE_READER_MEDIASOURCE,
            MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
            MF_SOURCE_READERF_ENDOFSTREAM,
            MF_SOURCE_READERF_ERROR,
            MF_VERSION,
            MFSTARTUP_LITE,
        },
        System::Com::{IStream, StructuredStorage::PROPVARIANT},
    },
    core::{GUID, HRESULT, HSTRING, Interface as _, s, w},
};

pub(crate) use self::stream::SharedFile;
use self::stream::StreamFailure;
use crate::{
    dll::load,
    error::{OsError, OsResultExt as _, required},
};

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

/// 作ったスレッドと違うスレッドでも使える、Media Foundationのオブジェクト。
pub(crate) struct FreeThreaded<T>(pub(crate) T);

impl<T> Deref for FreeThreaded<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

macro_rules! impl_send {
    ($($type:ty),*) => {$(
        // SAFETY: Media Foundationのオブジェクトは、呼び出したスレッドのアパートメントに属さず、直接のポインターで渡される。
        // 部品はすべてスレッド安全でなければならず、STAのオブジェクトにはできない(Microsoftの文書「Media Foundation and COM」)。
        // そのため、作ったスレッドと違うスレッドでも、使って解放できる。`Sync`ではないので、同時に使うのは1つのスレッドだけになる。
        unsafe impl Send for FreeThreaded<$type> {}
    )*};
}
impl_send!(IMFSourceReader, IMFMediaType, IMFSample);

/// 1つのストリームだけを読むリーダー。
pub(crate) struct Reader {
    reader: FreeThreaded<IMFSourceReader>,
    /// 失敗した後に開き直すための、ファイルと名前、復号した結果の形式。
    file: SharedFile,
    name: Option<HSTRING>,
    output: Option<FreeThreaded<IMFMediaType>>,
    stream: u32,
    /// `reader`が読むストリームの失敗。
    failure: StreamFailure,
    /// 失敗した後か。OSの文書は、`MF_SOURCE_READERF_ERROR`の後に、同じ`reader`を使わないよう求めている。
    pub(crate) is_broken: bool,
    // フィールドは宣言順に破棄される。上のオブジェクトを、Media Foundationの終了より先に解放する。
    platform: Platform,
}

/// [`Reader::open`]のエラー。
pub(crate) enum OpenError {
    /// Windowsに、Media Foundationがない。
    Unavailable(OsError),
    Open {
        error: OsError,
        /// ファイルの読み込みの失敗が原因なら、その内容。
        read_error: Option<FileIoError>,
    },
}

impl OpenError {
    fn new(error: OsError, failure: &StreamFailure) -> Self {
        Self::Open {
            error,
            read_error: failure.read_error(),
        }
    }
}

/// 読んだ標本。
pub(crate) struct Sample {
    /// ファイルに書かれた時刻(100ナノ秒)。
    pub(crate) timestamp: i64,
    pub(crate) sample: IMFSample,
    /// この標本から、形式が変わったか。
    pub(crate) format_changed: bool,
}

impl Sample {
    /// 標本のデータの全体を、`action`に渡す。
    pub(crate) fn with_bytes<T>(&self, action: impl FnOnce(&[u8]) -> T) -> Result<T, OsError> {
        /// 成功したロック。`action`がpanicしても、ロックを解く。
        struct Lock<'a>(&'a IMFMediaBuffer);

        impl Drop for Lock<'_> {
            fn drop(&mut self) {
                // 失敗しても、できることはない。
                // SAFETY: 成功したロックと1対1で対応する。
                let _ = unsafe { self.0.Unlock() };
            }
        }

        // SAFETY: 前提条件はない。
        let buffer =
            unsafe { self.sample.ConvertToContiguousBuffer() }.os("ConvertToContiguousBuffer")?;
        let mut data = std::ptr::null_mut();
        let mut len = 0;
        // SAFETY: 渡すポインターは書き込み可能である。
        unsafe { buffer.Lock(&mut data, None, Some(&mut len)) }.os("Lock")?;
        let _lock = Lock(&buffer);
        Ok(action(if data.is_null() {
            &[]
        } else {
            // SAFETY: ロックしている間、`data`は`len`バイトの読み取り可能な領域である。
            unsafe { std::slice::from_raw_parts(data, len as usize) }
        }))
    }
}

impl Reader {
    /// `stream`がなければ`None`を返す。
    pub(crate) fn open(
        file: SharedFile,
        name: Option<&str>,
        stream: MF_SOURCE_READER_CONSTANTS,
    ) -> Result<Option<Self>, OpenError> {
        let platform = Platform::start().map_err(OpenError::Unavailable)?;
        let name = name.map(HSTRING::from);
        let (bytes, failure) = file.open_stream();
        let reader = match Self::create(&platform, bytes, name.as_ref()) {
            Ok(reader) => reader,
            Err(error) => {
                // ファイルの破棄で起きたpanicも、`check`で再開する。
                drop(file);
                return failure
                    .check(Err(error))
                    .map_err(|error| OpenError::new(error, &failure));
            }
        };
        failure.resume_panic();
        let reader = Self {
            reader: FreeThreaded(reader),
            file,
            name,
            output: None,
            stream: stream.0 as u32,
            failure,
            is_broken: false,
            platform,
        };
        match reader.select_stream() {
            Err(error) if error.code() == MF_E_INVALIDSTREAMNUMBER.0 => Ok(None),
            result => {
                let result = reader.failure.check(result);
                result.map_err(|error| OpenError::new(error, &reader.failure))?;
                Ok(Some(reader))
            }
        }
    }

    /// 失敗した`reader`を、新しいものに替える。
    fn reopen(&mut self) -> Result<(), OsError> {
        let (bytes, failure) = self.file.open_stream();
        // 前のリーダーの処理がOSのスレッドに残っていても、その失敗は、新しい記録に混ざらない。
        self.failure = failure;
        let reader = Self::create(&self.platform, bytes, self.name.as_ref());
        self.reader = FreeThreaded(self.failure.check(reader)?);
        self.failure.check(self.select_stream())?;
        self.apply_output()
    }

    /// `stream`だけを読むようにする。
    fn select_stream(&self) -> Result<(), OsError> {
        // SAFETY: ストリームの番号は、どれも文書で定められた値である。
        unsafe {
            (self.reader)
                .SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)
                .and_then(|()| self.reader.SetStreamSelection(self.stream, true))
        }
        .os("SetStreamSelection")
    }

    fn create(
        platform: &Platform,
        stream: IStream,
        name: Option<&HSTRING>,
    ) -> Result<IMFSourceReader, OsError> {
        let mut bytes = None;
        // SAFETY: `stream`は有効なストリームで、`bytes`は書き込み可能である。
        unsafe { (platform.0.create_byte_stream)(stream.as_raw(), &mut bytes) }
            .ok()
            .os("MFCreateMFByteStreamOnStream")?;
        let bytes = required(bytes, "MFCreateMFByteStreamOnStream")?;
        // 中身から形式が分からないときに、拡張子で判定できるようにする。名前がなくても、中身だけで判定できる。
        if let (Some(name), Ok(attributes)) = (name, bytes.cast::<IMFAttributes>()) {
            // SAFETY: 文字列は、呼び出しの間有効である。
            unsafe { attributes.SetString(&MF_BYTESTREAM_ORIGIN_NAME, name) }.os("SetString")?;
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
    pub(crate) fn native_type(&self) -> Result<IMFMediaType, OsError> {
        // SAFETY: ストリームの番号は有効である。
        unsafe { self.reader.GetNativeMediaType(self.stream, 0) }.os("GetNativeMediaType")
    }

    /// 復号した結果の形式。
    pub(crate) fn current_type(&self) -> Result<IMFMediaType, OsError> {
        // SAFETY: ストリームの番号は有効である。
        unsafe { self.reader.GetCurrentMediaType(self.stream) }.os("GetCurrentMediaType")
    }

    /// ファイルの読み込みに失敗していれば、その内容を返す。
    pub(crate) fn read_error(&self) -> Option<FileIoError> {
        self.failure.read_error()
    }

    /// 復号した結果の形式を選ぶ。`output`は`Platform::media_type`で作る。
    pub(crate) fn set_output(&mut self, output: IMFMediaType) -> Result<(), OsError> {
        self.output = Some(FreeThreaded(output));
        self.apply_output()
    }

    /// 復号した結果として求める形式を作る。
    pub(crate) fn media_type(&self, major: &GUID, subtype: &GUID) -> Result<IMFMediaType, OsError> {
        self.platform.media_type(major, subtype)
    }

    fn apply_output(&self) -> Result<(), OsError> {
        // SAFETY: ストリームの番号と形式は有効である。
        let result =
            unsafe { (self.reader).SetCurrentMediaType(self.stream, None, self.output.as_deref()) };
        self.failure.check(result.os("SetCurrentMediaType"))
    }

    /// 動画全体の長さ(100ナノ秒)。
    pub(crate) fn duration(&self) -> Result<u64, OsError> {
        let stream = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
        // SAFETY: 渡す参照は有効である。
        let result = unsafe {
            self.reader
                .GetPresentationAttribute(stream, &MF_PD_DURATION)
        }
        .and_then(|value| u64::try_from(&value));
        self.failure.check(result.os("GetPresentationAttribute"))
    }

    /// 次の標本を読む。終わりに達していれば`None`を返す。
    ///
    /// 失敗した後は、`seek`に成功するまで呼ばない。
    pub(crate) fn read(&mut self) -> Result<Option<Sample>, OsError> {
        self.is_broken = true;
        let sample = self.read_sample()?;
        self.is_broken = false;
        Ok(sample)
    }

    fn read_sample(&self) -> Result<Option<Sample>, OsError> {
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
            self.failure.check(result.os("ReadSample"))?;
            let is_set = |flag: i32| flags & flag as u32 != 0;
            if is_set(MF_SOURCE_READERF_ERROR.0) {
                let error = OsError::new("ReadSample", E_FAIL);
                return Err(self.failure.error().unwrap_or(error));
            }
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
    ///
    /// 失敗した後なら開き直す。OSの先読みだけが失敗したときも、その後の呼び出しは失敗するので、同じく開き直す。
    pub(crate) fn seek(&mut self, time: u64) -> Result<(), OsError> {
        let is_broken = self.is_broken || self.failure.is_failed();
        self.is_broken = true;
        if is_broken {
            self.reopen()?;
        }
        let position = PROPVARIANT::from(i64::try_from(time).unwrap_or(i64::MAX));
        // SAFETY: 渡す参照は有効である。時刻の形式のヌルのGUIDは、100ナノ秒の単位を表す。
        let result = unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &position) };
        self.failure.check(result.os("SetCurrentPosition"))?;
        self.is_broken = false;
        Ok(())
    }
}

pub(crate) fn number(attributes: &IMFMediaType, key: &GUID) -> windows::core::Result<u32> {
    // SAFETY: 渡す参照は有効である。
    unsafe { attributes.GetUINT32(key) }
}

/// 形式の種類。
pub(crate) fn subtype(media_type: &IMFMediaType) -> Result<GUID, OsError> {
    // SAFETY: 渡す参照は有効である。
    unsafe { media_type.GetGUID(&MF_MT_SUBTYPE) }.os("GetGUID")
}
