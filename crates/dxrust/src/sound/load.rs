//! 音の読み込みと複製。

use std::{
    ffi::OsString,
    io::Cursor,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

use dxrust_codec::vorbis;
use dxrust_core::{
    FileError,
    FileRead,
    LoopArea,
    PcmSound,
    SampleSource,
    SoundDataError,
    SoundFormat,
    SoundId,
    StreamLoop,
    StreamParts,
    WavReader,
};

use super::{
    CreateLoopArea,
    Sound,
    SoundData,
    SoundDataType,
    SoundResource,
    backend::Shared,
    codec::CodecFile,
    stream::{OpenedSound, StreamThread},
};
use crate::{CoreError, Dx, Error, ResourceId, SoundError, handle::Handle};

/// 同時に重ねて再生できる数を指定しないときの値。原典と同じ。
const DEFAULT_BUFFER_NUM: usize = 3;

/// 同時に重ねて再生できる最大の数。原典と同じ。
const MAX_BUFFER_NUM: usize = 10;

/// 音声ファイルを読む処理です。DxLibの`DX_READSOUNDFUNCTION_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ReadSoundFunction {
    /// 圧縮していない音を、dxrustが読む処理。WAVファイルを扱います。
    ///
    /// 使わない設定にしても、[`Self::Acm`]か[`Self::MediaFoundation`]が、同じファイルを読むことがあります。
    Pcm,
    /// Ogg Vorbisファイルを、dxrustが読む処理。
    Ogg,
    /// WAVファイルの中の圧縮した音を、WindowsのACM(Audio Compression Manager)で読む処理。
    Acm,
    /// MP3、WMA、AACなどを、WindowsのMedia Foundationで読む処理。
    MediaFoundation,
}

/// 登録する音のデータ。
pub(super) enum SoundInput {
    Memory(PcmSound),
    Stream(StreamParts),
}

impl From<PcmSound> for SoundInput {
    fn from(sound: PcmSound) -> Self {
        Self::Memory(sound)
    }
}

impl SoundInput {
    fn samples_per_sec(&self) -> u32 {
        match self {
            Self::Memory(sound) => sound.format().samples_per_sec,
            // 音を加えていない並びは、登録できない。
            Self::Stream(parts) => parts.format().map_or(1, |format| format.samples_per_sec),
        }
    }
}

fn add_source<S: SampleSource + 'static>(
    shared: &Shared,
    source: S,
    others: Vec<S>,
    is_3d: bool,
) -> SoundId {
    let mut mixer = shared.mixer();
    if is_3d {
        mixer.add_3d(source, others)
    } else {
        mixer.add(source, others)
    }
}

pub(super) fn check_buffer_num(buffer_num: usize) -> Result<(), Error> {
    if (1..=MAX_BUFFER_NUM).contains(&buffer_num) {
        Ok(())
    } else {
        Err(CoreError::invalid_argument("buffer_num", "1から10までにしてください").into())
    }
}

/// ループ範囲を書いたファイルのパスを作る。`music.wav`なら`music_loop.txt`になる。
fn loop_text_path(path: &Path) -> PathBuf {
    let mut name = path.file_stem().map(OsString::from).unwrap_or_default();
    name.push("_loop.txt");
    path.with_file_name(name)
}

/// 音の読み込みの関数です。
///
/// 次の音声ファイルを読み込めます。
///
/// - WAVファイル(RIFFとRF64)の、整数と浮動小数点数の圧縮していない音
/// - Ogg Vorbisファイル。16ビットの整数に変換します
/// - WAVファイルの中の、ADPCMなどの圧縮した音。WindowsのACMにコーデックがあるもの
/// - MP3、WMA、AAC(拡張子が`m4a`や`aac`のファイル)、FLACなど、WindowsのMedia Foundationが対応するもの。
///   音声の入った動画ファイルでは、最初の音声を読みます。AVIでは、Windowsが先頭の約2ミリ秒を返しません
///
/// 最後の2つは、Windowsの版や構成によって、読めるものが異なります。コーデックがないときは、
/// [`SoundDataError::CodecUnavailable`]か[`SoundDataError::UnknownFileFormat`]、WAVファイルでは
/// [`SoundDataError::UnsupportedSampleFormat`]を返します。MP3などでは、圧縮の仕組みにより、始めと終わりに短い
/// 無音が付くことがあります。隙間なく繰り返す音には、WAVかOgg Vorbisを使ってください。
///
/// 音声ファイルの内容を読む関数では、[`Dx::set_create_sound_data_type`]で、すべてメモリに置くか、再生しながら少しずつ
/// 読むかを選べます。
///
/// 音には、読み込むときに次の順でループ範囲を設定します。先に見つけたものだけを使います。
///
/// 1. [`Dx::set_create_sound_loop_area_time_pos`]か[`Dx::set_create_sound_loop_area_sample_pos`]で設定した範囲
/// 2. ファイルから読むときは、同じフォルダーの`ファイル名_loop.txt`(`music.wav`なら`music_loop.txt`)に書いた範囲
/// 3. 音声ファイルの中に書かれた範囲。WAVファイルでは`smpl`チャンク、Ogg Vorbisファイルではコメントの
///    `LOOPSTART`(始まり)と`LOOPLENGTH`(長さ)。どちらもサンプル数です
///
/// テキストファイルには、サンプル数で`LOOPSTART=始まり`に続けて、`LOOPEND=終わり`か`LOOPLENGTH=長さ`と書きます。
///
/// 出力機器がなくても、読み込みと、長さなどの取得はできます。
impl Dx {
    /// 音声ファイルを読み込みます。`LoadSoundMem`に当たります。
    ///
    /// 同時に3つまで重ねて再生できます。
    ///
    /// ```no_run
    /// use dxrust::PlayType;
    ///
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let shot = dx.load_sound_mem("shot.wav")?;
    /// dx.play_sound_mem(&shot, PlayType::Back, true)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - ファイルを読めないときは[`FileError`]。
    /// - 音のデータを扱えないときは[`SoundDataError`]。
    /// - ループ範囲を書いたテキストが不正なときと、範囲が音の長さに合わないときも[`SoundDataError`]。
    /// - [`DxBuilder::not_sound`](crate::DxBuilder::not_sound)の設定のときは[`SoundError::Disabled`](crate::SoundError::Disabled)。
    /// - 音を出力するスレッドを作れないときは[`SoundError::CreateThread`](crate::SoundError::CreateThread)。
    pub fn load_sound_mem(&self, path: impl AsRef<Path>) -> Result<Sound, Error> {
        self.load_sound_mem_base(path, DEFAULT_BUFFER_NUM)
    }

    /// 同時に重ねて再生できる数を指定して、音声ファイルを読み込みます。
    /// `LoadSoundMemBase`と`LoadSoundMemToBufNumSitei`に当たります。
    ///
    /// # Errors
    ///
    /// `buffer_num`が1から10までにないときは[`Error::Core`]。ほかは[`Dx::load_sound_mem`]と同じです。
    pub fn load_sound_mem_base(
        &self,
        path: impl AsRef<Path>,
        buffer_num: usize,
    ) -> Result<Sound, Error> {
        check_buffer_num(buffer_num)?;
        let data_type = self.create_sound_data_type();
        self.load_sound_file(path.as_ref(), buffer_num, data_type, self.create_3d_sound())
    }

    pub(crate) fn load_sound_file(
        &self,
        path: &Path,
        buffer_num: usize,
        data_type: SoundDataType,
        is_3d: bool,
    ) -> Result<Sound, Error> {
        let data_type = self.data_type_for_pitch(data_type);
        let data = self.open_sound(self.file_read_open(path)?, data_type)?;
        // 使わないときは、テキストファイルを開かない。
        let create = &self.enter().sound.create;
        let needs_text = !create.ignore_loop_area.get() && create.loop_area.borrow().is_none();
        let text_area = if needs_text {
            self.read_loop_text(path)?
        } else {
            None
        };
        let area = text_area.or(data.loop_area());
        self.create_sound(data.into_input()?, buffer_num, area, is_3d)
    }

    /// 前奏と、その後に繰り返す部分の2つの音声ファイルから、1つの音を作ります。`LoadSoundMem2`に当たります。
    ///
    /// 再生すると、`intro`を1回再生した後、`repeat`を繰り返します。重ねて再生することはできません。
    /// ファイルに書かれたループ範囲と、読み込みのときのループ範囲の設定は使いません。
    ///
    /// # Errors
    ///
    /// 2つの音の形式が異なるときは[`SoundDataError::FormatMismatch`]。ほかは[`Dx::load_sound_mem`]と同じです。
    pub fn load_sound_mem2(
        &self,
        intro: impl AsRef<Path>,
        repeat: impl AsRef<Path>,
    ) -> Result<Sound, Error> {
        let data_type = self.create_sound_data_type();
        let intro = self.open_sound(self.file_read_open(intro)?, data_type)?;
        let repeat = self.open_sound(self.file_read_open(repeat)?, data_type)?;
        self.create_sound2(intro, repeat)
    }

    /// メモリにある音声ファイルの内容から、音を作ります。`LoadSoundMemByMemImage`に当たります。
    ///
    /// 同時に3つまで重ねて再生できます。内容は複製するため、戻った後に`file_image`を破棄できます。
    ///
    /// # Errors
    ///
    /// ファイルとテキストのエラーを除き、[`Dx::load_sound_mem`]と同じです。
    pub fn load_sound_mem_by_mem_image(&self, file_image: &[u8]) -> Result<Sound, Error> {
        self.load_sound_mem_by_mem_image_base(file_image, DEFAULT_BUFFER_NUM)
    }

    /// 同時に重ねて再生できる数を指定して、メモリにある音声ファイルの内容から、音を作ります。
    /// `LoadSoundMemByMemImageBase`と`LoadSoundMemByMemImageToBufNumSitei`に当たります。
    ///
    /// # Errors
    ///
    /// `buffer_num`が1から10までにないときは[`Error::Core`]。
    /// ほかは[`Dx::load_sound_mem_by_mem_image`]と同じです。
    pub fn load_sound_mem_by_mem_image_base(
        &self,
        file_image: &[u8],
        buffer_num: usize,
    ) -> Result<Sound, Error> {
        self.enter();
        check_buffer_num(buffer_num)?;
        let data_type = self.create_sound_data_type();
        self.load_sound_image(file_image, buffer_num, data_type, self.create_3d_sound())
    }

    pub(crate) fn load_sound_image(
        &self,
        file_image: &[u8],
        buffer_num: usize,
        data_type: SoundDataType,
        is_3d: bool,
    ) -> Result<Sound, Error> {
        let data_type = self.data_type_for_pitch(data_type);
        let file = FileRead::open_mem(file_image.to_vec());
        let data = self.open_sound(file, data_type)?;
        let area = data.loop_area();
        self.create_sound(data.into_input()?, buffer_num, area, is_3d)
    }

    /// 標本だけのデータと、その形式から、音を作ります。`LoadSoundMemByMemImage2`に当たります。
    ///
    /// 重ねて再生することはできません。`samples`が標本の組の途中で終わる場合は、最後の組を捨てます。
    ///
    /// ```no_run
    /// use dxrust::{PlayType, SampleFormat, SoundFormat};
    ///
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// // 440Hzの音を1秒間鳴らす。
    /// let samples: Vec<u8> = (0..44100)
    ///     .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 44100.0).sin())
    ///     .flat_map(|value| ((value * 8000.0) as i16).to_le_bytes())
    ///     .collect();
    /// let format = SoundFormat::new(44100, 1, SampleFormat::I16);
    /// let tone = dx.load_sound_mem_by_mem_image2(&samples, format)?;
    /// dx.play_sound_mem(&tone, PlayType::Normal, true)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 形式を扱えないときは[`SoundDataError::UnsupportedFormat`]。
    /// ほかは[`Dx::load_sound_mem_by_mem_image`]と同じです。
    pub fn load_sound_mem_by_mem_image2(
        &self,
        samples: &[u8],
        format: SoundFormat,
    ) -> Result<Sound, Error> {
        self.enter();
        let data = PcmSound::new(format, samples.to_vec())?;
        self.create_sound(data, 1, None, self.create_3d_sound())
    }

    /// メモリにある2つの音声ファイルの内容から、1つの音を作ります。`LoadSoundMem2ByMemImage`に当たります。
    ///
    /// 再生の仕方は[`Dx::load_sound_mem2`]と同じです。
    ///
    /// # Errors
    ///
    /// ファイルのエラーを除き、[`Dx::load_sound_mem2`]と同じです。
    pub fn load_sound_mem2_by_mem_image(
        &self,
        intro_image: &[u8],
        repeat_image: &[u8],
    ) -> Result<Sound, Error> {
        self.enter();
        let intro = self.open_sound_image(intro_image)?;
        let repeat = self.open_sound_image(repeat_image)?;
        self.create_sound2(intro, repeat)
    }

    fn open_sound_image(&self, file_image: &[u8]) -> Result<OpenedSound, Error> {
        let file = FileRead::open_mem(file_image.to_vec());
        self.open_sound(file, self.create_sound_data_type())
    }

    /// 埋め込まれたリソースの音声ファイルから、音を作ります。`LoadSoundMemByResource`に当たります。
    ///
    /// リソースの指定の仕方は[`Dx::resource_info`]と同じです。
    ///
    /// # Errors
    ///
    /// リソースを読めないときは、[`Dx::resource_info`]と同じエラー。
    /// ほかは[`Dx::load_sound_mem_by_mem_image_base`]と同じです。
    pub fn load_sound_mem_by_resource<'a>(
        &self,
        name: impl Into<ResourceId<'a>>,
        kind: impl Into<ResourceId<'a>>,
        buffer_num: usize,
    ) -> Result<Sound, Error> {
        self.load_sound_mem_by_mem_image_base(self.resource_info(name, kind)?, buffer_num)
    }

    /// 音を複製します。`DuplicateSoundMem`に当たります。
    ///
    /// 音のデータは共有するため、メモリはほとんど増えません。音のデータとループ範囲だけを引き継ぎ、音量や
    /// パンなどの設定と、再生の状態は引き継ぎません。
    ///
    /// # Errors
    ///
    /// - `buffer_num`が1から10までにないときは[`Error::Core`]。
    /// - ストリーム再生の音([`SoundDataType`]を参照)では[`SoundError::StreamDuplication`](crate::SoundError::StreamDuplication)。
    pub fn duplicate_sound_mem(&self, sound: &Sound, buffer_num: usize) -> Result<Sound, Error> {
        let inner = self.enter();
        check_buffer_num(buffer_num)?;
        let (area, is_3d) = sound.with(inner, |sound| (sound.loop_area(), sound.is_3d()))?;
        let SoundData::Memory(data) = &sound.0.get(inner)?.data else {
            return Err(SoundError::StreamDuplication.into());
        };
        self.register_sound(data.clone().into(), buffer_num, area, is_3d)
    }

    pub(super) fn read_sound(&self, bytes: Vec<u8>) -> Result<PcmSound, Error> {
        // OSのコーデックを使う間に設定が変わってもよいように、借用を手放す。
        let disabled = self.disable_read_sound_function_mask();
        let mut unsupported = None;
        if !disabled.contains(&ReadSoundFunction::Pcm) && PcmSound::is_wav(&bytes) {
            // 読めなければ、元の内容をOSのコーデックに渡す。
            match WavReader::new(Cursor::new(&bytes)) {
                Err(error @ SoundDataError::UnsupportedSampleFormat { .. }) => {
                    unsupported = Some(error);
                }
                _ => return Ok(PcmSound::from_wav(bytes)?),
            }
        } else if !disabled.contains(&ReadSoundFunction::Ogg) {
            match vorbis::read_sound(&bytes) {
                Err(SoundDataError::UnknownFileFormat) => {}
                result => return Ok(result?),
            }
        }
        let file = FileRead::open_mem(bytes);
        Ok(CodecFile::open(file, &disabled, unsupported)?.read()?)
    }

    /// ループ範囲を書いたファイルを読む。ファイルがなければ`None`を返す。
    fn read_loop_text(&self, path: &Path) -> Result<Option<LoopArea>, Error> {
        match self.file_read_fully_load(loop_text_path(path)) {
            Ok(text) => Ok(Some(LoopArea::parse_text(&text)?)),
            Err(Error::Core(CoreError::File(FileError::Open { source, .. })))
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// 読み込みのときの設定を適用して、音を登録する。`area`は、音声ファイルなどで指定された範囲。
    pub(super) fn create_sound(
        &self,
        data: impl Into<SoundInput>,
        buffer_num: usize,
        area: Option<LoopArea>,
        is_3d: bool,
    ) -> Result<Sound, Error> {
        let data = data.into();
        let create = &self.enter().sound.create;
        let samples = |time| dxrust_core::milli_seconds_to_samples(data.samples_per_sec(), time);
        let (file_area, set_area) = if create.ignore_loop_area.get() {
            (None, None)
        } else {
            match &*create.loop_area.borrow() {
                Some(CreateLoopArea::Time(time)) => {
                    (None, Some((samples(time.start)..samples(time.end)).into()))
                }
                Some(CreateLoopArea::Samples(range)) => (None, Some(range.clone().into())),
                None => (area, None),
            }
        };
        // 設定した範囲は、音程と長さを変えた後の音での範囲とする。
        let (data, file_area) = self.apply_pitch(data, file_area.unwrap_or_default())?;
        self.register_sound(data, buffer_num, set_area.unwrap_or(file_area), is_3d)
    }

    fn create_sound2(&self, intro: OpenedSound, repeat: OpenedSound) -> Result<Sound, Error> {
        match (intro, repeat) {
            (OpenedSound::Pcm(intro), OpenedSound::Pcm(repeat)) => {
                let data = PcmSound::with_intro(intro, repeat)?;
                let area = data.loop_area().unwrap_or_default();
                self.register_sound(data.into(), 1, area, self.create_3d_sound())
            }
            (intro, repeat) => {
                let mut parts = StreamParts::new();
                intro.add_to(&mut parts, StreamLoop::Count(0))?;
                let start = parts.total_samples();
                repeat.add_to(&mut parts, StreamLoop::Count(0))?;
                let area = LoopArea {
                    start: Some(start),
                    end: None,
                };
                let area = area.fit(parts.total_samples()).unwrap_or_default();
                self.register_sound(SoundInput::Stream(parts), 1, area, self.create_3d_sound())
            }
        }
    }

    pub(super) fn register_sound(
        &self,
        data: SoundInput,
        buffer_num: usize,
        area: LoopArea,
        is_3d: bool,
    ) -> Result<Sound, Error> {
        let inner = self.enter();
        inner.sound.start()?;
        let shared = Arc::clone(&inner.sound.shared);
        let (id, format, total_samples, data) = match data {
            SoundInput::Memory(data) => {
                let others = vec![data.clone(); buffer_num - 1];
                let id = add_source(&shared, data.clone(), others, is_3d);
                let (format, total_samples) = (data.format(), data.total_samples());
                (id, format, total_samples, SoundData::Memory(data))
            }
            SoundInput::Stream(parts) => {
                let (thread, source) = StreamThread::start(parts)?;
                inner.sound.add_stream(thread.buffer());
                let (format, total_samples) = (source.format(), source.total_samples());
                let id = add_source(&shared, source, Vec::new(), is_3d);
                (id, format, total_samples, SoundData::Stream(thread))
            }
        };
        let resource = SoundResource {
            id,
            format,
            total_samples,
            data,
            shared,
        };
        // ループ範囲の設定に失敗したときは、ここで破棄する。
        let sound = Sound(Handle::new(inner, resource));
        sound.with_mixer(inner, |mixer, id| mixer.set_loop_area(id, area))??;
        Ok(sound)
    }
}

/// 音を読み込むときの設定の関数です。すでに読み込んだ音には影響しません。
impl Dx {
    /// 読み込む音に設定するループ範囲を、ミリ秒で指定します。`SetCreateSoundLoopAreaTimePos`に当たります。
    ///
    /// `None`にすると、指定をやめます。[`Dx::set_create_sound_loop_area_sample_pos`]の指定を置き換えます。
    ///
    /// # Errors
    ///
    /// 始まりが終わりより前にないときは[`SoundDataError::EmptyLoopArea`]。
    pub fn set_create_sound_loop_area_time_pos(
        &self,
        area: Option<Range<u64>>,
    ) -> Result<(), Error> {
        self.set_create_loop_area(area, CreateLoopArea::Time)
    }

    /// [`Dx::set_create_sound_loop_area_time_pos`]で設定した範囲を返します。
    /// `GetCreateSoundLoopAreaTimePos`に当たります。
    pub fn create_sound_loop_area_time_pos(&self) -> Option<Range<u64>> {
        match &*self.enter().sound.create.loop_area.borrow() {
            Some(CreateLoopArea::Time(area)) => Some(area.clone()),
            _ => None,
        }
    }

    /// 読み込む音に設定するループ範囲を、サンプル数で指定します。`SetCreateSoundLoopAreaSamplePos`に当たります。
    ///
    /// `None`にすると、指定をやめます。[`Dx::set_create_sound_loop_area_time_pos`]の指定を置き換えます。
    ///
    /// # Errors
    ///
    /// 始まりが終わりより前にないときは[`SoundDataError::EmptyLoopArea`]。
    pub fn set_create_sound_loop_area_sample_pos(
        &self,
        area: Option<Range<u64>>,
    ) -> Result<(), Error> {
        self.set_create_loop_area(area, CreateLoopArea::Samples)
    }

    /// [`Dx::set_create_sound_loop_area_sample_pos`]で設定した範囲を返します。
    /// `GetCreateSoundLoopAreaSamplePos`に当たります。
    pub fn create_sound_loop_area_sample_pos(&self) -> Option<Range<u64>> {
        match &*self.enter().sound.create.loop_area.borrow() {
            Some(CreateLoopArea::Samples(area)) => Some(area.clone()),
            _ => None,
        }
    }

    fn set_create_loop_area(
        &self,
        area: Option<Range<u64>>,
        unit: fn(Range<u64>) -> CreateLoopArea,
    ) -> Result<(), Error> {
        let create = &self.enter().sound.create;
        if let Some(Range { start, end }) = area.clone().filter(Range::is_empty) {
            return Err(SoundDataError::EmptyLoopArea { start, end }.into());
        }
        *create.loop_area.borrow_mut() = area.map(unit);
        Ok(())
    }

    /// 読み込む音に、ループ範囲を設定しないようにします。`SetCreateSoundIgnoreLoopAreaInfo`に当たります。
    ///
    /// `true`にすると、音声ファイルとテキストファイルに書かれた範囲と、
    /// [`Dx::set_create_sound_loop_area_time_pos`]などで設定した範囲を、すべて無視します。既定値は`false`です。
    pub fn set_create_sound_ignore_loop_area_info(&self, ignore: bool) {
        self.enter().sound.create.ignore_loop_area.set(ignore);
    }

    /// [`Dx::set_create_sound_ignore_loop_area_info`]の設定を返します。
    /// `GetCreateSoundIgnoreLoopAreaInfo`に当たります。
    pub fn create_sound_ignore_loop_area_info(&self) -> bool {
        self.enter().sound.create.ignore_loop_area.get()
    }

    /// 音声ファイルを読むときに使わない処理を設定します。`SetDisableReadSoundFunctionMask`に当たります。
    ///
    /// 前の設定を置き換えます。既定では、すべての処理を使います。
    pub fn set_disable_read_sound_function_mask(&self, functions: &[ReadSoundFunction]) {
        *self.enter().sound.create.disabled_functions.borrow_mut() = functions.to_vec();
    }

    /// 音声ファイルを読むときに使わない処理を返します。`GetDisableReadSoundFunctionMask`に当たります。
    pub fn disable_read_sound_function_mask(&self) -> Vec<ReadSoundFunction> {
        self.enter()
            .sound
            .create
            .disabled_functions
            .borrow()
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ループ範囲のファイル名を作る() {
        for (path, expected) in [
            ("music.wav", "music_loop.txt"),
            (r"C:\音\曲.v2.wav", r"C:\音\曲.v2_loop.txt"),
            (r"a.b\music", r"a.b\music_loop.txt"),
            ("a.b.wav", "a.b_loop.txt"),
        ] {
            assert_eq!(loop_text_path(Path::new(path)), Path::new(expected));
        }
    }
}
