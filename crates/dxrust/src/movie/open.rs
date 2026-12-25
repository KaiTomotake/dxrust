//! 動画を開く処理。

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use dxrust_core::{BaseImage, FileRead, ImageError};

use super::{
    Movie,
    MovieError,
    MovieResource,
    OpenMovieOptions,
    Player,
    decoder::{MovieDecoder, MovieInfo},
    file_name,
    media_foundation::VideoDecoder,
    sound::{MovieSound, SoundInput},
    theora::TheoraDecoder,
    timeline::Timeline,
};
use crate::{
    AsyncLoad,
    AsyncLoadTask,
    Dx,
    Error,
    GraphOptions,
    TransColor,
    handle::Handle,
    log::Chain,
    sound::backend::Shared,
};

/// 動画を開く関数と、画像の大きさを調べる関数です。
///
/// Ogg Theoraの動画(音声はOgg Vorbis)は、dxrustが復号します。どのWindowsでも使えます。
/// ほかの形式の復号には、Windowsの機能(Media Foundation)を使います。使える形式は、Windowsに入っている機能で決まります。
/// 標準では、H.264とAACのMP4、WMV、無圧縮のAVIなどを使えます。
///
/// 形式は、ファイルの名前ではなく、内容で判定します。
impl Dx {
    /// 動画ファイルを開きます。`OpenMovieToGraph`に当たります。
    ///
    /// 開いた動画は先頭で止まっていて、画像には最初のフレームが入っています。
    /// 書庫の中のファイルや、[`Dx::change_stream_function`]で設定した方法で読むファイルも使えます。
    /// 再生する間は、ファイルを少しずつ読みます。映像と音声のために、ファイルを別々に開き、別々のスレッドで読みます。
    /// 形式を調べるためにも、1度開きます。Ogg Theoraの動画だけは、開くときに、映像と音声のそれぞれで、ファイル全体を1度読みます。
    ///
    /// 音声がある動画では、音声も再生します。音声だけを使えないときは、その原因をログに出力し、映像だけを再生します。
    /// 途中で音声を復号できなくなったときも同じで、残りは無音になります。
    /// 圧縮されていない動画のうち、1画素が16ビット以下のRGBのものと、YUVのものは、OSの変換により、
    /// 奇数の幅と高さが1だけ大きくなり、映像が引き伸ばされることがあります。
    /// 音声は、フレームの数から求めた動画の長さで終わり、それより長い分は鳴りません。
    ///
    /// ```no_run
    /// use dxrust::PlayType;
    ///
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let movie = dx.open_movie_to_graph("opening.mp4")?;
    /// dx.play_movie_to_graph(&movie, PlayType::Back)?;
    /// while dx.process_message()? && dx.movie_state_to_graph(&movie)? {
    ///     dx.clear_draw_screen()?;
    ///     dx.draw_graph(0, 0, movie.graph(), false)?;
    ///     dx.screen_flip()?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - ファイルを開けないときは[`FileError::Open`](crate::FileError::Open)。
    /// - Ogg Theoraの動画ではなく、動画を再生する機能がWindowsにないときは[`MovieError::Unavailable`]。
    /// - 動画として読めないときは[`MovieError::Open`]、映像がないときは[`MovieError::NoVideoStream`]。
    /// - 画像を作れないときは、[`Dx::make_graph`]と同じエラー。
    #[doc(alias = "OpenMovieToGraphWithStrLen")]
    pub fn open_movie_to_graph(&self, path: impl AsRef<Path>) -> Result<Movie, Error> {
        self.open_movie_to_graph_with_options(path, &OpenMovieOptions::default())
    }

    /// 設定を指定して、動画ファイルを開きます。`OpenMovieToGraph`に当たります。
    ///
    /// # Errors
    ///
    /// - [`OpenMovieOptions::right_image_alpha`]を設定し、映像の幅が1のときは[`ImageError::InvalidSize`]。
    /// - ほかは[`Dx::open_movie_to_graph`]と同じです。
    pub fn open_movie_to_graph_with_options(
        &self,
        path: impl AsRef<Path>,
        options: &OpenMovieOptions,
    ) -> Result<Movie, Error> {
        let path = path.as_ref();
        self.open_movie(Some(path), *options, || self.file_read_open(path))
    }

    /// メモリにある動画ファイルを開きます。
    ///
    /// `Vec<u8>`や`Arc<[u8]>`を渡せます。データは、動画を閉じるまで保持します。
    ///
    /// # Errors
    ///
    /// ファイルに関するものを除き、[`Dx::open_movie_to_graph_with_options`]と同じです。
    pub fn open_movie_to_graph_from_mem(
        &self,
        file_image: impl Into<Arc<[u8]>>,
        options: &OpenMovieOptions,
    ) -> Result<Movie, Error> {
        let file_image = file_image.into();
        self.open_movie(None, *options, || {
            Ok(FileRead::open_mem(Arc::clone(&file_image)))
        })
    }

    /// `open`は、呼ぶたびに同じファイルを新しく開く。
    fn open_movie(
        &self,
        path: Option<&Path>,
        options: OpenMovieOptions,
        open: impl Fn() -> Result<FileRead, Error>,
    ) -> Result<Movie, Error> {
        let shared = self.prepare_movie()?;
        PreparedMovie::open(&open, path, options, shared)?.movie(self)
    }

    /// 描画を使えるかを確かめ、動画の音声を登録するミキサーを返す。
    ///
    /// 音を使わない設定なら、内側の`None`を返す。音を出力できないときは、内側の`Err`を返す。
    fn prepare_movie(&self) -> Result<Result<Option<Arc<Shared>>, Error>, Error> {
        let inner = self.enter();
        inner.graphics.get()?;
        if inner.sound.check_enabled().is_err() {
            return Ok(Ok(None));
        }
        Ok(inner
            .sound
            .start()
            .map(|()| Some(Arc::clone(&inner.sound.shared))))
    }

    /// 動画ファイルの映像の幅と高さを返します。`GetMovieImageSize_File`に当たります。
    ///
    /// [`Dx::open_movie_to_graph`]で開いたときの画像の大きさと同じです。Ogg Theoraの動画では、ファイル全体を1度読みます。
    ///
    /// # Errors
    ///
    /// 画像に関するものを除き、[`Dx::open_movie_to_graph`]と同じです。
    #[doc(alias = "GetMovieImageSize_File_WithStrLen")]
    pub fn movie_image_size_file(&self, path: impl AsRef<Path>) -> Result<(u32, u32), Error> {
        let path = path.as_ref();
        let name = path.to_string_lossy();
        let opened = Opened::open(&|| self.file_read_open(path), Some(&name), false)?;
        Ok(opened.info.size)
    }

    /// メモリにある動画ファイルの、映像の幅と高さを返します。`GetMovieImageSize_Mem`に当たります。
    ///
    /// # Errors
    ///
    /// ファイルに関するものを除き、[`Dx::movie_image_size_file`]と同じです。
    pub fn movie_image_size_mem(
        &self,
        file_image: impl Into<Arc<[u8]>>,
    ) -> Result<(u32, u32), Error> {
        self.enter();
        let file_image = file_image.into();
        let open = || Ok(FileRead::open_mem(Arc::clone(&file_image)));
        Ok(Opened::open(&open, None, false)?.info.size)
    }
}

/// 最初の画像まで復号した動画。
struct PreparedMovie {
    path: Option<PathBuf>,
    options: OpenMovieOptions,
    decoder: Box<dyn MovieDecoder + Send>,
    info: MovieInfo,
    image: BaseImage,
    /// `Err`なら、映像だけを再生する。
    sound: Result<Option<MovieSound>, Error>,
}

impl PreparedMovie {
    /// `open`は、呼ぶたびに同じファイルを新しく開く。`shared`は、`Dx::prepare_movie`で得たもの。
    fn open(
        open: &dyn Fn() -> Result<FileRead, Error>,
        path: Option<&Path>,
        options: OpenMovieOptions,
        shared: Result<Option<Arc<Shared>>, Error>,
    ) -> Result<Self, Error> {
        let name = path.map(Path::to_string_lossy);
        let Opened {
            mut decoder,
            info,
            sound,
        } = Opened::open(open, name.as_deref(), options.color_a8r8g8b8)?;
        let image = decoder.read(0).map_err(MovieError::Open)?;
        let image = image.ok_or(MovieError::NoVideoStream)?;
        if options.right_image_alpha && info.size.0 < 2 {
            let height = info.size.1;
            return Err(ImageError::InvalidSize { width: 0, height }.into());
        }
        let sound = shared.and_then(|shared| {
            let Some(shared) = shared else {
                return Ok(None);
            };
            let duration = info.rate.time_of(info.total_frames);
            Ok(MovieSound::open(shared, open()?, sound, duration)?)
        });
        Ok(Self {
            path: path.map(PathBuf::from),
            options,
            decoder,
            info,
            image,
            sound,
        })
    }

    fn movie(self, dx: &Dx) -> Result<Movie, Error> {
        let Self {
            path,
            options,
            decoder,
            info,
            image,
            sound,
        } = self;
        let (width, height) = info.size;
        let width = if options.right_image_alpha {
            width / 2
        } else {
            width
        };
        let graph = dx.make_graph_with_options(
            width,
            height,
            &GraphOptions {
                alpha_channel: options.right_image_alpha || info.has_alpha,
                trans_color: TransColor::None,
                ..GraphOptions::default()
            },
        )?;
        let inner = dx.enter();
        let sound = sound.unwrap_or_else(|error| {
            // 記録に失敗しても、映像は再生できる。
            let _ = (inner.log).add_system(format_args!(
                "動画{}の音声を使えません: {}",
                file_name(path.as_deref()),
                Chain(&error)
            ));
            None
        });
        let image = Rc::new(image);
        let resource = MovieResource {
            graph,
            path,
            right_image_alpha: options.right_image_alpha,
            size: info.size,
            decoder: RefCell::new(decoder),
            sound,
            needs_seek: Cell::new(false),
            player: RefCell::new(Player {
                timeline: Timeline::new(info.rate, info.total_frames),
                volume: 0,
                image: Rc::clone(&image),
                image_updated: true,
                last_update: None,
            }),
        };
        resource
            .graph
            .write_whole(inner, &*resource.graph_image(&image)?)?;
        let movie = Handle::new(inner, resource);
        inner.movie.movies.borrow_mut().push(movie.downgrade());
        Ok(Movie(movie))
    }
}

/// 動画の読み込みです。
///
/// 形式の判定、最初のフレームの復号、音声の用意を、別のスレッドで行います。
impl AsyncLoad<'_> {
    /// [`Dx::open_movie_to_graph`]の、別のスレッドで行う版です。
    pub fn open_movie_to_graph(&self, path: impl AsRef<Path>) -> AsyncLoadTask<Movie> {
        self.open_movie_to_graph_with_options(path, &OpenMovieOptions::default())
    }

    /// [`Dx::open_movie_to_graph_with_options`]の、別のスレッドで行う版です。
    pub fn open_movie_to_graph_with_options(
        &self,
        path: impl AsRef<Path>,
        options: &OpenMovieOptions,
    ) -> AsyncLoadTask<Movie> {
        let path = path.as_ref().to_owned();
        let open_path = self.dx.async_load_path(&path);
        let options = *options;
        self.start(
            self.dx.prepare_movie(),
            move |loader, shared| {
                let open = || loader.file_read_open(&open_path);
                PreparedMovie::open(&open, Some(&path), options, shared)
            },
            |dx, prepared| prepared.movie(dx),
        )
    }

    /// [`Dx::open_movie_to_graph_from_mem`]の、別のスレッドで行う版です。
    pub fn open_movie_to_graph_from_mem(
        &self,
        file_image: impl Into<Arc<[u8]>>,
        options: &OpenMovieOptions,
    ) -> AsyncLoadTask<Movie> {
        let file_image = file_image.into();
        let options = *options;
        self.start(
            self.dx.prepare_movie(),
            move |_, shared| {
                let open = || Ok(FileRead::open_mem(Arc::clone(&file_image)));
                PreparedMovie::open(&open, None, options, shared)
            },
            |dx, prepared| prepared.movie(dx),
        )
    }
}

/// 形式を判定して開いた動画。
struct Opened {
    decoder: Box<dyn MovieDecoder + Send>,
    info: MovieInfo,
    /// 同じファイルの音声を開く方法。
    sound: SoundInput,
}

impl Opened {
    /// Ogg Theoraの動画なら`TheoraDecoder`で、ほかはMedia Foundationで開く。ファイルの名前では判定しない。
    ///
    /// `open`は、呼ぶたびに同じファイルを新しく開く。`name`と`keep_alpha`は、`VideoDecoder::open`に渡す。
    fn open(
        open: &dyn Fn() -> Result<FileRead, Error>,
        name: Option<&str>,
        keep_alpha: bool,
    ) -> Result<Self, Error> {
        if let Some(decoder) = TheoraDecoder::open(open()?).map_err(MovieError::Open)? {
            return Ok(Self {
                info: decoder.info().ok_or(MovieError::NoVideoStream)?,
                sound: SoundInput::Theora(decoder.timing()),
                decoder: Box::new(decoder),
            });
        }
        let decoder = VideoDecoder::open(open()?, name, keep_alpha)?;
        Ok(Self {
            info: decoder.info(),
            sound: SoundInput::MediaFoundation(name.map(Into::into)),
            decoder: Box::new(decoder),
        })
    }
}
