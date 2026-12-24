//! 動画を開く処理。

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use dxrust_core::{FileRead, ImageError};

use super::{
    Movie,
    MovieError,
    MovieResource,
    OpenMovieOptions,
    Player,
    decoder::MovieDecoder as _,
    file_name,
    media_foundation::VideoDecoder,
    sound::MovieSound,
    timeline::Timeline,
};
use crate::{Dx, Error, GraphOptions, TransColor, app::Inner, handle::Handle, log::Chain};

/// 動画を開く関数と、画像の大きさを調べる関数です。
///
/// 動画の復号には、Windowsの機能(Media Foundation)を使います。使える形式は、Windowsに入っている機能で決まります。
/// 標準では、H.264とAACのMP4、WMV、無圧縮のAVIなどを使えます。
impl Dx {
    /// 動画ファイルを開きます。`OpenMovieToGraph`に当たります。
    ///
    /// 開いた動画は先頭で止まっていて、画像には最初のフレームが入っています。
    /// 書庫の中のファイルや、[`Dx::change_stream_function`]で設定した方法で読むファイルも使えます。
    /// 再生する間は、ファイルを少しずつ読みます。映像と音声のために、ファイルを2回開き、別々のスレッドで読みます。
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
    /// - 動画を再生する機能がWindowsにないときは[`MovieError::Unavailable`]。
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
        self.enter().graphics.get()?;
        let name = path.map(Path::to_string_lossy);
        let mut decoder = VideoDecoder::open(open()?, name.as_deref(), options.color_a8r8g8b8)?;
        let info = decoder.info();
        let image = decoder.read(0).map_err(MovieError::Open)?.map(Rc::new);
        let image = image.ok_or(MovieError::NoVideoStream)?;

        let (width, height) = info.size;
        let width = if options.right_image_alpha {
            if width < 2 {
                return Err(ImageError::InvalidSize { width: 0, height }.into());
            }
            width / 2
        } else {
            width
        };
        let graph = self.make_graph_with_options(
            width,
            height,
            &GraphOptions {
                alpha_channel: options.right_image_alpha || info.has_alpha,
                trans_color: TransColor::None,
                ..GraphOptions::default()
            },
        )?;

        let timeline = Timeline::new(info.rate, info.total_frames);
        let sound = open().and_then(|file| {
            let duration = info.rate.time_of(info.total_frames);
            (self.enter()).open_movie_sound(file, name.map(Into::into), duration)
        });
        let inner = self.enter();
        let sound = sound.unwrap_or_else(|error| {
            // 記録に失敗しても、映像は再生できる。
            let _ = (inner.log).add_system(format_args!(
                "動画{}の音声を使えません: {}",
                file_name(path),
                Chain(&error)
            ));
            None
        });
        let resource = MovieResource {
            graph,
            path: path.map(PathBuf::from),
            right_image_alpha: options.right_image_alpha,
            size: info.size,
            decoder: RefCell::new(Box::new(decoder)),
            sound,
            needs_seek: Cell::new(false),
            player: RefCell::new(Player {
                timeline,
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

    /// 動画ファイルの映像の幅と高さを返します。`GetMovieImageSize_File`に当たります。
    ///
    /// [`Dx::open_movie_to_graph`]で開いたときの画像の大きさと同じです。
    ///
    /// # Errors
    ///
    /// 画像に関するものを除き、[`Dx::open_movie_to_graph`]と同じです。
    #[doc(alias = "GetMovieImageSize_File_WithStrLen")]
    pub fn movie_image_size_file(&self, path: impl AsRef<Path>) -> Result<(u32, u32), Error> {
        let path = path.as_ref();
        let file = self.file_read_open(path)?;
        let decoder = VideoDecoder::open(file, Some(&path.to_string_lossy()), false)?;
        Ok(decoder.info().size)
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
        let file = FileRead::open_mem(file_image.into());
        Ok(VideoDecoder::open(file, None, false)?.info().size)
    }
}

impl Inner {
    fn open_movie_sound(
        &self,
        file: FileRead,
        name: Option<String>,
        duration: u64,
    ) -> Result<Option<MovieSound>, Error> {
        self.sound.start()?;
        let shared = Arc::clone(&self.sound.shared);
        Ok(MovieSound::open(shared, file, name, duration)?)
    }
}
