//! 再生しながら標本を用意する、ストリーム再生。
//!
//! 先読みとループの処理は`dxrust_core::StreamBuffer`にあり、ここではファイルの読み取り、スレッド、公開する関数を扱う。

use std::{
    cell::Cell,
    io::SeekFrom,
    panic::resume_unwind,
    path::Path,
    sync::Arc,
    thread,
    time::Duration,
};

use dxrust_codec::vorbis::{self, VorbisStream};
use dxrust_core::{
    FileRead,
    LoopArea,
    PcmSound,
    PlayPlan,
    PreparedStream,
    SoundDataError,
    Stream,
    StreamBuffer,
    StreamLoop,
    StreamParts,
    StreamSource,
    WavReader,
};

use super::{
    ReadSoundFunction,
    Sound,
    codec::{CodecFile, CodecStream},
    load::SoundInput,
    prepare::{PreparedSound, SoundLoadSettings},
};
use crate::{CoreError, Dx, Error, SoundError, error::OsError};

/// 再生の仕方を変えるときに、標本がそろうのを待つ最長の時間。過ぎたら、音が欠けても再生を続ける。
const PREPARE_TIMEOUT: Duration = Duration::from_secs(1);

/// 音のデータを、再生のためにどう用意するかです。DxLibの`DX_SOUNDDATATYPE_…`に当たります。
///
/// [`Self::MemNoPress`]のほかは、再生しながら、約2秒先までの標本を別のスレッドで用意します(ストリーム再生)。長い音でも
/// メモリをあまり使わず、早く読み込めます。その代わり、次の制限があります。
///
/// - 重ねて再生できません。`buffer_num`の指定は無視します
/// - [`Dx::duplicate_sound_mem`]で複製できません
/// - 用意が再生に間に合わないと、その部分が無音になります
///
/// MP3など、Windowsのコーデックで読むファイルでは、正確な長さを調べるために、読み込むときに全体を1度復号します。
/// また、前の位置に戻ると、先頭から復号し直します(ADPCMなど、途中から正しく復号できる形式を除きます)。長い曲を後ろの
/// 位置から繰り返すと、用意が間に合わないことがあります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SoundDataType {
    /// 読み込むときに、すべての標本を展開してメモリに置きます。短い効果音に向きます。
    #[default]
    MemNoPress,
    /// ファイルの内容をそのままメモリに置き、再生する部分だけを展開します。
    MemPress,
    /// ファイルを開いたままにし、再生する部分だけを読みます。
    ///
    /// Ogg Vorbisファイルでは、読み込むときに全体を1度調べます。メモリの内容から作る音では、
    /// [`Self::MemPress`]と同じです。
    File,
}

/// 標本を用意するスレッド。
pub(super) struct StreamThread {
    buffer: Arc<StreamBuffer>,
    thread: Cell<Option<thread::JoinHandle<()>>>,
}

impl StreamThread {
    /// 標本の用意を始め、ミキサーに渡す供給元とともに返す。供給元を破棄すると、スレッドが終わる。
    pub(super) fn start(parts: StreamParts) -> Result<(Self, StreamSource), Error> {
        let buffer = StreamBuffer::new(&parts)
            .ok_or_else(|| CoreError::invalid_argument("stream", "音を1つ以上加えてください"))?;
        let buffer = Arc::new(buffer);
        let thread = thread::Builder::new()
            .name("dxrust-sound-stream".to_owned())
            .spawn({
                let buffer = Arc::clone(&buffer);
                move || buffer.run(parts)
            })
            .map_err(|error| SoundError::CreateThread(OsError::from_io("CreateThread", &error)))?;
        let source = StreamSource::new(Arc::clone(&buffer));
        let thread = Cell::new(Some(thread));
        Ok((Self { buffer, thread }, source))
    }

    pub(super) fn prepare(&self, plan: PlayPlan) -> Result<PreparedStream, Error> {
        let result = self.buffer.prepare(plan, PREPARE_TIMEOUT);
        self.resume_panic();
        Ok(result?)
    }

    /// 標本を読めなかった原因を、1回だけ返す。
    pub(super) fn check(&self) -> Result<(), Error> {
        self.resume_panic();
        match self.buffer.take_error() {
            Some(error) => Err(error.into()),
            None => Ok(()),
        }
    }

    /// 利用者の`Stream`で起きたpanicを再開する。
    fn resume_panic(&self) {
        // 持ち主がいる間に閉じるのは、スレッドがpanicしたときだけである。
        if self.buffer.is_closed()
            && let Some(thread) = self.thread.take()
            && let Err(payload) = thread.join()
        {
            resume_unwind(payload);
        }
    }

    /// スレッドが終わり、ファイルを閉じるのを待つ。先に供給元を破棄しておく。
    pub(super) fn join(&self) {
        if let Some(thread) = self.thread.take() {
            // 破棄する音で起きたpanicは、伝えない。
            let _ = thread.join();
        }
    }

    #[cfg(feature = "testing")]
    pub(super) fn buffer(&self) -> &StreamBuffer {
        &self.buffer
    }
}

/// 続けて鳴らす音を集めるための値です。DxLibの、`AddStreamSoundMem`で音を加える途中のハンドルに当たります。
///
/// [`Dx::add_stream_sound_mem_to_file`]などで音を加え、[`Dx::setup_stream_sound_mem`]で再生できる[`Sound`]にします。
#[derive(Debug, Default)]
pub struct StreamSound(StreamParts);

impl StreamSound {
    /// 音を加えていない状態で作ります。
    pub fn new() -> Self {
        Self::default()
    }

    /// 加えた音の、全体の長さをサンプル数で返します。
    ///
    /// 決まった回数の繰り返しは、すべて含めます。終わりのない繰り返しは、1回分だけを含めます。
    pub fn total_samples(&self) -> u64 {
        self.0.total_samples()
    }
}

/// 複数の音をつないだ、ストリーム再生の音を作る関数です。
///
/// 音ごとに、繰り返す回数を[`StreamLoop`]で指定できます。
///
/// ```no_run
/// use dxrust::{PlayType, SoundDataType, StreamLoop, StreamSound};
///
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// // 前奏の後にループ部を繰り返し、最後に終奏を鳴らす曲を作る。
/// let mut stream = StreamSound::new();
/// let file = SoundDataType::File;
/// dx.add_stream_sound_mem_to_file(&mut stream, "intro.ogg", StreamLoop::Count(0), file)?;
/// dx.add_stream_sound_mem_to_file(&mut stream, "loop.ogg", StreamLoop::Infinite, file)?;
/// dx.add_stream_sound_mem_to_file(&mut stream, "ending.ogg", StreamLoop::Count(0), file)?;
/// let bgm = dx.setup_stream_sound_mem(stream)?;
/// dx.play_sound_mem(&bgm, PlayType::Back, true)?;
/// // 今の周回が終わると、終奏に進む。
/// dx.stop_sound_mem(&bgm, true)?;
/// # Ok(())
/// # }
/// ```
///
/// 再生、停止、位置や音量の設定には、[`Dx::play_sound_mem`]など、ほかの[`Sound`]と同じ関数を使います。位置と長さは、
/// すべての音を、決まった回数の繰り返しも含めて順に並べたものとして数えます。
///
/// ファイルなどに書かれたループ範囲と、[`Dx::set_create_sound_loop_area_time_pos`]などの設定は使いません。
/// [`Dx::set_loop_area_sample_pos_sound_mem`]などでループ範囲を設定すると、音ごとの終わりのない繰り返しよりも優先します。
///
/// 加える関数は、失敗したときに`stream`を変えません。どの関数も、前に加えた音と形式(チャンネルの数、サンプリング周波数、
/// 標本の形式)が異なるときは[`SoundDataError::FormatMismatch`]、全体が長すぎるときは[`SoundDataError::TooLong`]を返します。
/// Ogg Vorbisの標本の形式は、16ビットの整数とします。
impl Dx {
    /// 音声ファイルを加えます。`AddStreamSoundMemToFile`に当たります。
    ///
    /// # Errors
    ///
    /// - ファイルを読めないときは[`FileError`](crate::FileError)。
    /// - 音のデータを扱えないときは[`SoundDataError`]。
    pub fn add_stream_sound_mem_to_file(
        &self,
        stream: &mut StreamSound,
        path: impl AsRef<Path>,
        loop_num: StreamLoop,
        data_type: SoundDataType,
    ) -> Result<(), Error> {
        let file = self.file_read_open(path)?;
        self.add_stream(stream, file, loop_num, data_type)
    }

    /// メモリにある音声ファイルの内容を加えます。`AddStreamSoundMemToMem`に当たります。
    ///
    /// 内容は複製します。[`SoundDataType::File`]は、[`SoundDataType::MemPress`]と同じです。
    ///
    /// # Errors
    ///
    /// 音のデータを扱えないときは[`SoundDataError`]。
    pub fn add_stream_sound_mem_to_mem(
        &self,
        stream: &mut StreamSound,
        file_image: &[u8],
        loop_num: StreamLoop,
        data_type: SoundDataType,
    ) -> Result<(), Error> {
        self.enter();
        let file = FileRead::open_mem(file_image.to_vec());
        self.add_stream(stream, file, loop_num, data_type)
    }

    /// 利用者が定義した読み込み元の、音声ファイルの内容を加えます。`AddStreamSoundMem`に当たります。
    ///
    /// [`SoundDataType::File`]では、音を破棄するまで、再生に合わせて別のスレッドで`source`を読みます。`source`がpanicすると、
    /// [`Dx::play_sound_mem`]や[`Dx::check_sound_mem`]などで再開し、その後の音は無音になります。ほかの種類では、この関数の中ですべて読みます。
    /// 音を破棄するときは、読み取りの途中なら、終わるのを待ちます。
    ///
    /// # Errors
    ///
    /// - `source`を読めないときは[`FileError`](crate::FileError)か[`SoundDataError::Read`]。
    /// - 音のデータを扱えないときは[`SoundDataError`]。
    pub fn add_stream_sound_mem(
        &self,
        stream: &mut StreamSound,
        source: impl Stream + 'static,
        loop_num: StreamLoop,
        data_type: SoundDataType,
    ) -> Result<(), Error> {
        self.enter();
        self.add_stream(stream, FileRead::new(source)?, loop_num, data_type)
    }

    fn add_stream(
        &self,
        stream: &mut StreamSound,
        file: FileRead,
        loop_num: StreamLoop,
        data_type: SoundDataType,
    ) -> Result<(), Error> {
        let sound = (self.sound_load_settings()).open_sound(file, data_type)?;
        Ok(sound.add_to(&mut stream.0, loop_num)?)
    }

    /// 加えた音を続けて再生する[`Sound`]を作ります。`SetupStreamSoundMem`に当たります。
    ///
    /// 重ねて再生することはできません。
    ///
    /// # Errors
    ///
    /// - 音を1つも加えていないときは[`Error::Core`]。
    /// - スレッドを作れないときは[`SoundError::CreateThread`]。
    pub fn setup_stream_sound_mem(&self, stream: StreamSound) -> Result<Sound, Error> {
        self.enter();
        self.register_sound(PreparedSound {
            input: SoundInput::Stream(stream.0),
            buffer_num: 1,
            area: LoopArea::default(),
            is_3d: self.create_3d_sound(),
        })
    }

    /// BGMに向いた設定で、音声ファイルを読み込みます。`LoadBGM`に当たります。
    ///
    /// 拡張子が`wav`なら[`SoundDataType::File`]、ほかは[`SoundDataType::MemPress`]で読み込みます。
    /// [`Dx::set_create_sound_data_type`]の設定は使いません。ほかは[`Dx::load_sound_mem`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::load_sound_mem`]と同じです。
    pub fn load_bgm(&self, path: impl AsRef<Path>) -> Result<Sound, Error> {
        self.enter();
        let path = path.as_ref();
        let settings = (self.sound_load_settings()).with_data_type(bgm_data_type(path));
        self.register_sound(settings.load_file(&self.loader(), path, 1)?)
    }

    /// 音を読み込むときの、データの用意の仕方を設定します。`SetCreateSoundDataType`に当たります。
    ///
    /// [`Dx::load_sound_mem`]、[`Dx::load_sound_mem2`]、[`Dx::load_sound_mem_by_mem_image`]、[`Dx::play_sound_file`]と、
    /// それらに似た、音声ファイルの内容を読む関数に影響します。既定値は[`SoundDataType::MemNoPress`]です。
    /// 標本だけのデータや[`SoftSound`](crate::SoftSound)から作る音は、常にすべてメモリに置きます。
    /// すでに読み込んだ音には影響しません。
    pub fn set_create_sound_data_type(&self, data_type: SoundDataType) {
        self.enter().sound.create.data_type.set(data_type);
    }

    /// [`Dx::set_create_sound_data_type`]の設定を返します。`GetCreateSoundDataType`に当たります。
    pub fn create_sound_data_type(&self) -> SoundDataType {
        self.enter().sound.create.data_type.get()
    }
}

/// BGMに向いた、データの用意の仕方。
pub(super) fn bgm_data_type(path: &Path) -> SoundDataType {
    let is_wav = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("wav"));
    if is_wav {
        SoundDataType::File
    } else {
        SoundDataType::MemPress
    }
}

impl SoundLoadSettings {
    /// `data_type`に従って音声ファイルを開く。`file`は先頭にあるものとする。
    pub(super) fn open_sound(
        &self,
        mut file: FileRead,
        data_type: SoundDataType,
    ) -> Result<OpenedSound, Error> {
        match data_type {
            SoundDataType::MemNoPress => {
                return Ok(OpenedSound::Pcm(self.read_sound(file.fully_load()?)?));
            }
            SoundDataType::MemPress => file = FileRead::open_mem(file.fully_load()?),
            SoundDataType::File => {}
        }
        let disabled = &self.disabled_functions;
        let mut unsupported = None;
        let start = SeekFrom::Start(file.tell());
        let mut header = [0; 12];
        let read = file.read(&mut header)?;
        file.seek(start);
        if !disabled.contains(&ReadSoundFunction::Pcm) && PcmSound::is_wav(&header[..read]) {
            match WavReader::new(&mut file) {
                Err(error @ SoundDataError::UnsupportedSampleFormat { .. }) => {
                    unsupported = Some(error);
                }
                Err(error) => return Err(error.into()),
                Ok(_) => return Ok(OpenedSound::Wav(WavReader::new(file)?)),
            }
        } else if !disabled.contains(&ReadSoundFunction::Ogg) {
            let comments = vorbis::read_comments(&mut file);
            file.seek(start);
            if comments != Err(SoundDataError::UnknownFileFormat) {
                return Ok(OpenedSound::Ogg(Box::new(VorbisStream::new(file)?)));
            }
        }
        let sound = CodecFile::open(file, disabled, unsupported)?.into_stream()?;
        Ok(OpenedSound::Codec(sound))
    }
}

/// 開いた音声ファイル。
pub(super) enum OpenedSound {
    Pcm(PcmSound),
    Wav(WavReader<FileRead>),
    Ogg(Box<VorbisStream<FileRead>>),
    Codec(CodecStream),
}

impl OpenedSound {
    /// ファイルに書かれたループ範囲。
    pub(super) fn loop_area(&self) -> Option<LoopArea> {
        match self {
            Self::Pcm(sound) => sound.loop_area(),
            Self::Wav(sound) => sound.loop_area(),
            Self::Ogg(sound) => sound.loop_area(),
            Self::Codec(sound) => sound.loop_area(),
        }
    }

    pub(super) fn add_to(
        self,
        parts: &mut StreamParts,
        loop_num: StreamLoop,
    ) -> Result<(), SoundDataError> {
        match self {
            Self::Pcm(sound) => parts.add(sound, loop_num),
            Self::Wav(sound) => parts.add(sound, loop_num),
            Self::Ogg(sound) => parts.add(*sound, loop_num),
            Self::Codec(sound) => parts.add(sound, loop_num),
        }
    }

    pub(super) fn into_input(self) -> Result<SoundInput, SoundDataError> {
        if let Self::Pcm(sound) = self {
            return Ok(SoundInput::Memory(sound));
        }
        let mut parts = StreamParts::new();
        self.add_to(&mut parts, StreamLoop::Count(0))?;
        Ok(SoundInput::Stream(parts))
    }
}
