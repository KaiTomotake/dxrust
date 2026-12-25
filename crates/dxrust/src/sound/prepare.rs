//! 音を読み込んで、登録できる形にする処理。`Dx`のスレッド以外でも使える。

use std::path::{Path, PathBuf};

use dxrust_core::{
    FileError,
    FileRead,
    LoopArea,
    PcmSound,
    SoftSound,
    SoundFormat,
    StreamLoop,
    StreamParts,
};

use super::{
    CreateLoopArea,
    ReadSoundFunction,
    Sound,
    SoundDataType,
    load::{DEFAULT_BUFFER_NUM, SoundInput, check_buffer_num, loop_text_path},
    pitch::PitchSettings,
    stream::{OpenedSound, bgm_data_type},
};
use crate::{AsyncLoad, AsyncLoadTask, CoreError, Dx, Error, ResourceId, loader::Loader};

/// 音を読み込むときの設定の写し。
#[derive(Clone)]
pub(crate) struct SoundLoadSettings {
    pub(super) disabled_functions: Vec<ReadSoundFunction>,
    pub(super) data_type: SoundDataType,
    loop_area: Option<CreateLoopArea>,
    ignore_loop_area: bool,
    pub(super) pitch: PitchSettings,
    is_3d: bool,
}

/// 登録するだけの状態にした音。
pub(crate) struct PreparedSound {
    pub(super) input: SoundInput,
    pub(super) buffer_num: usize,
    pub(super) area: LoopArea,
    pub(super) is_3d: bool,
}

impl Dx {
    pub(crate) fn sound_load_settings(&self) -> SoundLoadSettings {
        let create = &self.enter().sound.create;
        SoundLoadSettings {
            disabled_functions: create.disabled_functions.borrow().clone(),
            data_type: create.data_type.get(),
            loop_area: create.loop_area.borrow().clone(),
            ignore_loop_area: create.ignore_loop_area.get(),
            pitch: create.pitch.get(),
            is_3d: create.is_3d.get(),
        }
    }
}

impl SoundLoadSettings {
    /// 曲を読み込む設定にする。
    pub(crate) fn for_music(self) -> Self {
        Self {
            data_type: SoundDataType::MemPress,
            is_3d: false,
            ..self
        }
    }

    pub(super) fn with_data_type(self, data_type: SoundDataType) -> Self {
        Self { data_type, ..self }
    }

    /// 音声ファイルを読む。`path`が相対パスなら、読み込み方法の現在のフォルダーを基準にする。
    pub(crate) fn load_file(
        &self,
        loader: &Loader,
        path: &Path,
        buffer_num: usize,
    ) -> Result<PreparedSound, Error> {
        let data = self.open_sound(loader.file_read_open(path)?, self.data_type_for_pitch())?;
        // 使わないときは、テキストファイルを開かない。
        let text_area = if !self.ignore_loop_area && self.loop_area.is_none() {
            read_loop_text(loader, path)?
        } else {
            None
        };
        let area = text_area.or(data.loop_area());
        self.prepare(data.into_input()?, buffer_num, area)
    }

    /// メモリにある音声ファイルの内容を読む。
    pub(crate) fn load_image(
        &self,
        file_image: Vec<u8>,
        buffer_num: usize,
    ) -> Result<PreparedSound, Error> {
        let file = FileRead::open_mem(file_image);
        let data = self.open_sound(file, self.data_type_for_pitch())?;
        let area = data.loop_area();
        self.prepare(data.into_input()?, buffer_num, area)
    }

    /// 標本だけのデータから作る。
    pub(super) fn load_samples(
        &self,
        samples: Vec<u8>,
        format: SoundFormat,
    ) -> Result<PreparedSound, Error> {
        self.prepare(PcmSound::new(format, samples)?.into(), 1, None)
    }

    /// 前奏と、繰り返す部分の2つのファイルから作る。
    pub(super) fn load_file2(
        &self,
        intro: FileRead,
        repeat: impl FnOnce() -> Result<FileRead, Error>,
    ) -> Result<PreparedSound, Error> {
        let intro = self.open_sound(intro, self.data_type)?;
        let repeat = self.open_sound(repeat()?, self.data_type)?;
        let (input, area) = match (intro, repeat) {
            (OpenedSound::Pcm(intro), OpenedSound::Pcm(repeat)) => {
                let data = PcmSound::with_intro(intro, repeat)?;
                let area = data.loop_area();
                (data.into(), area)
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
                let area = area.fit(parts.total_samples());
                (SoundInput::Stream(parts), area)
            }
        };
        Ok(PreparedSound {
            input,
            buffer_num: 1,
            area: area.unwrap_or_default(),
            is_3d: self.is_3d,
        })
    }

    pub(super) fn load_images2(
        &self,
        intro_image: Vec<u8>,
        repeat_image: Vec<u8>,
    ) -> Result<PreparedSound, Error> {
        self.load_file2(FileRead::open_mem(intro_image), || {
            Ok(FileRead::open_mem(repeat_image))
        })
    }

    /// 音程、長さ、ループ範囲の設定を適用する。`area`は、音声ファイルなどで指定された範囲。
    pub(super) fn prepare(
        &self,
        data: SoundInput,
        buffer_num: usize,
        area: Option<LoopArea>,
    ) -> Result<PreparedSound, Error> {
        let samples = |time| dxrust_core::milli_seconds_to_samples(data.samples_per_sec(), time);
        let (file_area, set_area) = if self.ignore_loop_area {
            (None, None)
        } else {
            match &self.loop_area {
                Some(CreateLoopArea::Time(time)) => {
                    (None, Some((samples(time.start)..samples(time.end)).into()))
                }
                Some(CreateLoopArea::Samples(range)) => (None, Some(range.clone().into())),
                None => (area, None),
            }
        };
        // 設定した範囲は、音程と長さを変えた後の音での範囲とする。
        let (input, file_area) = self.apply_pitch(data, file_area.unwrap_or_default())?;
        Ok(PreparedSound {
            input,
            buffer_num,
            area: set_area.unwrap_or(file_area),
            is_3d: self.is_3d,
        })
    }
}

/// ループ範囲を書いたファイルを読む。ファイルがなければ`None`を返す。
fn read_loop_text(loader: &Loader, path: &Path) -> Result<Option<LoopArea>, Error> {
    match loader.file_read_fully_load(&loop_text_path(path)) {
        Ok(text) => Ok(Some(LoopArea::parse_text(&text)?)),
        Err(Error::Core(CoreError::File(FileError::Open { source, .. })))
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// 音の読み込みです。
///
/// 音を読み込むときの設定([`Dx::set_create_sound_data_type`]、[`Dx::set_create_sound_pitch_rate`]など)は、呼んだときのものを使います。
impl AsyncLoad<'_> {
    /// [`Dx::load_sound_mem`]の、別のスレッドで行う版です。
    pub fn load_sound_mem(&self, path: impl AsRef<Path>) -> AsyncLoadTask<Sound> {
        self.load_sound_mem_base(path, DEFAULT_BUFFER_NUM)
    }

    /// [`Dx::load_sound_mem_base`]の、別のスレッドで行う版です。
    pub fn load_sound_mem_base(
        &self,
        path: impl AsRef<Path>,
        buffer_num: usize,
    ) -> AsyncLoadTask<Sound> {
        self.load_sound_file(path.as_ref(), buffer_num, self.dx.sound_load_settings())
    }

    /// [`Dx::load_bgm`]の、別のスレッドで行う版です。
    pub fn load_bgm(&self, path: impl AsRef<Path>) -> AsyncLoadTask<Sound> {
        let path = path.as_ref();
        let settings = self.dx.sound_load_settings();
        self.load_sound_file(path, 1, settings.with_data_type(bgm_data_type(path)))
    }

    fn load_sound_file(
        &self,
        path: &Path,
        buffer_num: usize,
        settings: SoundLoadSettings,
    ) -> AsyncLoadTask<Sound> {
        let path = self.dx.async_load_path(path);
        self.load_sound(
            check_buffer_num(buffer_num).map(|()| path),
            settings,
            move |loader, settings, path: PathBuf| settings.load_file(loader, &path, buffer_num),
        )
    }

    /// [`Dx::load_sound_mem2`]の、別のスレッドで行う版です。
    pub fn load_sound_mem2(
        &self,
        intro: impl AsRef<Path>,
        repeat: impl AsRef<Path>,
    ) -> AsyncLoadTask<Sound> {
        let paths = (
            self.dx.async_load_path(intro.as_ref()),
            self.dx.async_load_path(repeat.as_ref()),
        );
        self.load_sound(
            Ok(paths),
            self.dx.sound_load_settings(),
            |loader, settings, (intro, repeat)| {
                settings.load_file2(loader.file_read_open(&intro)?, || {
                    loader.file_read_open(&repeat)
                })
            },
        )
    }

    /// [`Dx::load_sound_mem_by_mem_image`]の、別のスレッドで行う版です。
    pub fn load_sound_mem_by_mem_image(
        &self,
        file_image: impl Into<Vec<u8>>,
    ) -> AsyncLoadTask<Sound> {
        self.load_sound_mem_by_mem_image_base(file_image, DEFAULT_BUFFER_NUM)
    }

    /// [`Dx::load_sound_mem_by_mem_image_base`]の、別のスレッドで行う版です。
    pub fn load_sound_mem_by_mem_image_base(
        &self,
        file_image: impl Into<Vec<u8>>,
        buffer_num: usize,
    ) -> AsyncLoadTask<Sound> {
        self.load_sound(
            check_buffer_num(buffer_num).map(|()| file_image.into()),
            self.dx.sound_load_settings(),
            move |_, settings, file_image| settings.load_image(file_image, buffer_num),
        )
    }

    /// [`Dx::load_sound_mem_by_mem_image2`]の、別のスレッドで行う版です。
    pub fn load_sound_mem_by_mem_image2(
        &self,
        samples: impl Into<Vec<u8>>,
        format: SoundFormat,
    ) -> AsyncLoadTask<Sound> {
        self.load_sound(
            Ok(samples.into()),
            self.dx.sound_load_settings(),
            move |_, settings, samples| settings.load_samples(samples, format),
        )
    }

    /// [`Dx::load_sound_mem2_by_mem_image`]の、別のスレッドで行う版です。
    pub fn load_sound_mem2_by_mem_image(
        &self,
        intro_image: impl Into<Vec<u8>>,
        repeat_image: impl Into<Vec<u8>>,
    ) -> AsyncLoadTask<Sound> {
        self.load_sound(
            Ok((intro_image.into(), repeat_image.into())),
            self.dx.sound_load_settings(),
            |_, settings, (intro, repeat)| settings.load_images2(intro, repeat),
        )
    }

    /// [`Dx::load_sound_mem_by_resource`]の、別のスレッドで行う版です。
    pub fn load_sound_mem_by_resource<'a>(
        &self,
        name: impl Into<ResourceId<'a>>,
        kind: impl Into<ResourceId<'a>>,
        buffer_num: usize,
    ) -> AsyncLoadTask<Sound> {
        let file_image = check_buffer_num(buffer_num)
            .and_then(|()| Ok(self.dx.resource_info(name, kind)?.to_vec()));
        self.load_sound(
            file_image,
            self.dx.sound_load_settings(),
            move |_, settings, file_image| settings.load_image(file_image, buffer_num),
        )
    }

    fn load_sound<P: Send + 'static>(
        &self,
        source: Result<P, Error>,
        settings: SoundLoadSettings,
        load: impl FnOnce(&Loader, &SoundLoadSettings, P) -> Result<PreparedSound, Error>
        + Send
        + 'static,
    ) -> AsyncLoadTask<Sound> {
        self.start(
            source,
            move |loader, source| load(loader, &settings, source),
            |dx, prepared| dx.register_sound(prepared),
        )
    }

    /// [`Dx::load_soft_sound`]の、別のスレッドで行う版です。
    pub fn load_soft_sound(&self, path: impl AsRef<Path>) -> AsyncLoadTask<SoftSound> {
        let settings = self.dx.sound_load_settings();
        self.start(
            Ok(self.dx.async_load_path(path.as_ref())),
            move |loader, path| settings.read_soft_sound(loader.file_read_fully_load(&path)?),
            |_, soft_sound| Ok(soft_sound),
        )
    }

    /// [`Dx::load_soft_sound_from_mem_image`]の、別のスレッドで行う版です。
    pub fn load_soft_sound_from_mem_image(
        &self,
        file_image: impl Into<Vec<u8>>,
    ) -> AsyncLoadTask<SoftSound> {
        let settings = self.dx.sound_load_settings();
        self.start(
            Ok(file_image.into()),
            move |_, file_image| settings.read_soft_sound(file_image),
            |_, soft_sound| Ok(soft_sound),
        )
    }
}
