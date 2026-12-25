//! 動画の再生。
//!
//! 再生位置は`timeline.rs`、映像の復号に共通の形は`decoder.rs`、Media Foundationによる復号は
//! `media_foundation.rs`、Ogg Theoraの復号は`theora.rs`、音声は`sound.rs`にある。

mod control;
mod decoder;
mod media_foundation;
mod open;
mod play;
mod sound;
mod stream;
mod theora;
mod timeline;

use std::{
    cell::{Cell, RefCell},
    fmt,
    path::{Path, PathBuf},
    rc::Rc,
};

use dxrust_codec::theora::TheoraError;
use dxrust_core::{BaseImage, ColorData, FileIoError, ImageError, SoundDataError};

pub use self::play::MoviePlayType;
use self::{
    decoder::MovieDecoder,
    sound::MovieSound,
    timeline::{Step, Timeline},
};
use crate::{
    Error,
    Graph,
    GraphicsError,
    OsError,
    app::Inner,
    graphics::{Restoring, ignore_device_lost},
    handle::{Handle, HandleType, Resource, WeakHandle},
    log::Chain,
    system::now_hi_performance_count,
};

/// 動画の処理で起きるエラーです。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MovieError {
    /// 動画を再生する、Windowsの機能(Media Foundation)がありません。Ogg Theoraの動画では起きません。
    ///
    /// Windowsの「N」エディションではMedia Feature Packを、Windows Serverでは「メディア ファンデーション」の
    /// 機能を追加すると使えます。
    #[error("Media Foundationを使えません")]
    Unavailable(#[source] OsError),
    /// 動画ファイルではないか、壊れているか、対応していない形式です。
    #[error("動画を開けません")]
    Open(#[source] MovieDecodeError),
    /// ファイルに映像がありません。
    #[error("ファイルに映像がありません")]
    NoVideoStream,
    /// 再生の途中で復号できなくなりました。
    #[error("動画{}を復号できません", file_name(path.as_deref()))]
    Decode {
        /// 動画のファイル。メモリから開いた動画では`None`です。
        path: Option<PathBuf>,
        /// 原因。
        source: MovieDecodeError,
    },
    /// 再生中の動画では使えない機能です。先に[`Dx::pause_movie_to_graph`](crate::Dx::pause_movie_to_graph)で止めてください。
    #[error("再生中の動画では使えません")]
    Playing,
    /// 同じ動画の復号の途中で、再び操作しました。
    ///
    /// 復号の途中に呼ばれた、利用者のコールバックから操作したときのエラーです。
    #[error("動画の処理の途中です")]
    Busy,
}

/// 動画の映像か音声を復号できない原因です。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MovieDecodeError {
    /// OSの機能のエラーです。多くは、復号の機能(Media Foundation)のものです。
    #[error(transparent)]
    Os(#[from] OsError),
    /// Ogg Theoraの映像のエラーです。
    #[error(transparent)]
    Theora(TheoraError),
    /// Ogg Theoraの動画に入っている、Ogg Vorbisの音声のエラーです。
    #[error(transparent)]
    Sound(SoundDataError),
    /// Ogg Theoraの動画のファイルか、形式を調べているファイルを読めません。
    #[error("動画ファイルを読み取れません")]
    Read(#[source] FileIoError),
    /// 復号した画像を作れません。
    #[error(transparent)]
    Image(#[from] ImageError),
}

impl From<TheoraError> for MovieDecodeError {
    fn from(error: TheoraError) -> Self {
        match error {
            TheoraError::Read { source } => Self::Read(source),
            error => Self::Theora(error),
        }
    }
}

impl From<SoundDataError> for MovieDecodeError {
    fn from(error: SoundDataError) -> Self {
        match error {
            SoundDataError::Read { source } => Self::Read(source),
            error => Self::Sound(error),
        }
    }
}

fn file_name(path: Option<&Path>) -> String {
    path.map_or_else(String::new, |path| format!("`{}`", path.display()))
}

/// 動画を開くときの設定です。[`Dx::open_movie_to_graph_with_options`](crate::Dx::open_movie_to_graph_with_options)に渡します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OpenMovieOptions {
    /// `true`なら、映像の右半分の赤の成分を、左半分のアルファにします。`SetMovieRightImageAlphaFlag`に当たります。
    ///
    /// 画像の幅は、映像の幅の半分になります。
    #[doc(alias = "SetMovieRightImageAlphaFlag")]
    pub right_image_alpha: bool,
    /// `true`なら、1画素が32ビットの無圧縮の動画で、4バイト目をアルファにします。
    /// `SetMovieColorA8R8G8B8Flag`に当たります。
    ///
    /// ほかの形式の動画では、何も変わりません。
    #[doc(alias = "SetMovieColorA8R8G8B8Flag")]
    pub color_a8r8g8b8: bool,
}

/// 動画のハンドルです。[`Dx::open_movie_to_graph`](crate::Dx::open_movie_to_graph)で作ります。
///
/// [`graph`](Self::graph)が返す画像に、今のフレームが入ります。描画には、この画像を使います。
/// 画像は、再生中に[`Dx::process_message`](crate::Dx::process_message)を呼ぶたびに更新されます。
///
/// 複製(`clone`)した値は、同じ動画を指します。最後の値を破棄すると、再生を止めて動画を閉じます。
/// 残っている画像は、最後のフレームのままになります。
#[derive(Clone)]
pub struct Movie(Handle<MovieResource>);

struct MovieResource {
    graph: Graph,
    path: Option<PathBuf>,
    right_image_alpha: bool,
    /// 映像の大きさ。
    size: (u32, u32),
    /// 再生位置を変える処理の間、借用し続ける。この間は、利用者のコールバックが呼ばれうる。
    decoder: RefCell<Box<dyn MovieDecoder>>,
    /// 音声がないか、鳴らせなければ`None`。
    sound: Option<MovieSound>,
    /// `decoder`の位置を、読む前に合わせ直す必要がある。位置を変えるときと、復号に失敗した後に設定する。
    needs_seek: Cell<bool>,
    /// 復号や待つ処理の前に、借用を手放す。
    player: RefCell<Player>,
}

/// 再生の状態。
struct Player {
    timeline: Timeline,
    /// 音量(100分の1デシベル)。
    volume: i32,
    /// 今のフレームの、映像の全体の画像。
    image: Rc<BaseImage>,
    /// `image`が変わってから、まだ利用者が取得していない。
    image_updated: bool,
    /// 再生中に、最後に画像を更新した時刻。
    last_update: Option<u64>,
}

impl Resource for MovieResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::Movie);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let player = self.player.borrow();
        let (width, height) = self.size;
        write!(
            f,
            "大きさ {width}×{height}、フレームの数 {}",
            player.timeline.total()
        )?;
        match &self.path {
            Some(path) => write!(f, "、ファイル `{}`", path.display()),
            None => Ok(()),
        }
    }

    /// 今のフレームを、作り直した画像に書き込む。
    fn restore_contents(&self, restoring: &Restoring<'_>) -> Result<(), Error> {
        if self.graph.is_deleted() {
            // 画像を捨てる設定なら、更新する先がないため、再生を止める。
            self.stop();
            return Ok(());
        }
        let image = Rc::clone(&self.player.borrow().image);
        let image = self.graph_image(&image)?;
        self.graph.write_whole(restoring.dx.enter(), &image)
    }
}

impl fmt::Debug for Movie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Movie").finish_non_exhaustive()
    }
}

impl Movie {
    /// 今のフレームが入る画像を返します。
    ///
    /// [`Dx::draw_graph`](crate::Dx::draw_graph)などの、画像を使うすべての関数に渡せます。描画先にはできません。
    /// この画像から作った、画像の一部を使う画像も、一緒に更新されます。
    pub fn graph(&self) -> &Graph {
        &self.0.resource().graph
    }
}

/// すべての動画に共通の状態。
#[derive(Default)]
pub(crate) struct MovieState {
    movies: RefCell<Vec<WeakHandle<MovieResource>>>,
    /// ウィンドウが非アクティブで待っていた時間の合計(マイクロ秒)。
    waited: Cell<u64>,
    /// 非アクティブで待ち始めた時刻。
    paused_at: Cell<Option<u64>>,
    /// 試験のための、時計の代わりの値。
    #[cfg(feature = "testing")]
    pub(crate) clock: Cell<Option<u64>>,
}

impl MovieState {
    /// OSの時計の時刻(マイクロ秒)。
    fn clock(&self) -> u64 {
        #[cfg(feature = "testing")]
        if let Some(clock) = self.clock.get() {
            return clock;
        }
        now_hi_performance_count()
    }

    /// 再生位置を進める基準の時刻(マイクロ秒)。待っている間は進まない。
    fn now(&self) -> u64 {
        let clock = self.paused_at.get().unwrap_or_else(|| self.clock());
        clock.saturating_sub(self.waited.get())
    }

    /// ウィンドウが非アクティブで待っている間、再生位置を止める。
    pub(crate) fn set_paused(&self, paused: bool) {
        match (paused, self.paused_at.get()) {
            (true, None) => self.paused_at.set(Some(self.clock())),
            (false, Some(start)) => {
                let waited = self.clock().saturating_sub(start);
                self.waited.set(self.waited.get() + waited);
                self.paused_at.set(None);
            }
            _ => {}
        }
    }
}

/// 右半分の赤をアルファにした、左半分の画像を作る。
fn right_image_alpha(image: &BaseImage) -> Result<BaseImage, ImageError> {
    let (width, height) = (image.width() / 2, image.height());
    let row = width as usize * 4;
    let mut data = Vec::with_capacity(row * height as usize);
    for line in image.data().chunks(image.pitch()) {
        let (left, right) = line.split_at(row);
        for (left, right) in left.as_chunks().0.iter().zip(right.as_chunks().0) {
            // 画素は、青、緑、赤、アルファの順に並ぶ。
            let [blue, green, red, _] = *left;
            let [_, _, alpha, _]: [u8; 4] = *right;
            data.extend([blue, green, red, alpha]);
        }
    }
    BaseImage::from_raw(width, height, ColorData::ARGB8, row, data)
}

impl Player {
    fn is_playing(&self) -> bool {
        self.timeline.is_playing()
    }
}

impl MovieResource {
    fn timeline<T>(&self, action: impl FnOnce(&mut Timeline) -> T) -> T {
        action(&mut self.player.borrow_mut().timeline)
    }

    /// 映像の全体の画像から、`graph`に入れる画像を作る。
    fn graph_image(&self, image: &Rc<BaseImage>) -> Result<Rc<BaseImage>, ImageError> {
        if self.right_image_alpha {
            right_image_alpha(image).map(Rc::new)
        } else {
            Ok(Rc::clone(image))
        }
    }

    /// 映像と音声を止める。
    fn stop(&self) {
        self.timeline(Timeline::stop);
        if let Some(sound) = &self.sound {
            sound.stop();
        }
    }

    /// 復号器を使って、再生の状態を変える。失敗したら、再生を止める。
    fn with_decoder(
        &self,
        action: impl FnOnce(&mut dyn MovieDecoder) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let Ok(mut decoder) = self.decoder.try_borrow_mut() else {
            return Err(MovieError::Busy.into());
        };
        action(&mut **decoder).inspect_err(|_| self.stop())
    }

    /// `frame`の画像に更新する。画像が変わったかを返す。
    fn show(
        &self,
        inner: &Inner,
        decoder: &mut dyn MovieDecoder,
        frame: u64,
    ) -> Result<bool, Error> {
        // 途中で失敗するかpanicしたら、次に合わせ直す。
        let result = if self.needs_seek.replace(true) {
            decoder.seek(frame).and_then(|()| decoder.read(frame))
        } else {
            decoder.read(frame)
        };
        let Some(image) = result.map_err(|source| MovieError::Decode {
            path: self.path.clone(),
            source,
        })?
        else {
            self.needs_seek.set(false);
            return Ok(false);
        };
        let image = Rc::new(image);
        let graph_image = self.graph_image(&image)?;
        {
            let mut player = self.player.borrow_mut();
            player.image = image;
            player.image_updated = true;
        }
        // デバイスが失われていても、再生を続ける。画像は、デバイスを作り直すときに書き込む。
        ignore_device_lost(self.graph.write_whole(inner, &graph_image))?;
        self.needs_seek.set(false);
        Ok(true)
    }

    /// 止まっていれば、今のフレームから再生を始める。
    fn play(&self, inner: &Inner, looping: bool) -> Result<(), Error> {
        if self.graph.is_deleted() {
            // 表示できないので、音声も鳴らさない。
            return Err(GraphicsError::GraphDeleted.into());
        }
        self.with_decoder(|decoder| {
            let (playing, frame, time) = self.timeline(|timeline| {
                (
                    timeline.is_playing(),
                    timeline.frame(),
                    timeline.frame_time(),
                )
            });
            if playing {
                return Ok(());
            }
            if self.needs_seek.get() {
                self.show(inner, decoder, frame)?;
            }
            self.start(inner, time, |timeline, now| timeline.play(now, looping));
            Ok(())
        })
    }

    /// `time`からの音声を用意してから、`action`で時計を動かし、音声を鳴らす。
    ///
    /// 用意を待つ時間の分だけ、再生位置が進まないようにする。
    fn start(&self, inner: &Inner, time: u64, action: impl FnOnce(&mut Timeline, u64)) {
        if let Some(sound) = &self.sound {
            sound.prepare(time);
        }
        self.timeline(|timeline| action(timeline, inner.movie.now()));
        self.play_sound(inner);
    }

    /// 用意した音声を、今の再生位置から鳴らす。
    fn play_sound(&self, inner: &Inner) {
        if let Some(sound) = &self.sound {
            sound.play(self.timeline(|timeline| timeline.time(inner.movie.now())));
        }
    }

    /// 再生中なら、今の時刻のフレームまで進める。
    fn update(&self, inner: &Inner) -> Result<(), Error> {
        if self.graph.is_deleted() {
            // デバイスが失われたときに画像を捨てたので、表示できない。
            self.stop();
            return Ok(());
        }
        if let Some(sound) = &self.sound
            && let Some(error) = sound.take_error()
        {
            // 記録に失敗しても、映像は再生できる。
            let _ = (inner.log).add_system(format_args!(
                "動画{}の音声を途中から使えません: {}",
                file_name(self.path.as_deref()),
                Chain(&error)
            ));
        }
        self.with_decoder(|decoder| {
            let (step, frame) = self.timeline(|timeline| {
                let step = timeline.advance(inner.movie.now());
                (step, timeline.frame())
            });
            match step {
                Step::Same => return Ok(()),
                Step::Forward => {}
                Step::Restarted => self.needs_seek.set(true),
            }
            if self.show(inner, decoder, frame)? {
                self.player.borrow_mut().last_update = Some(inner.movie.clock());
            }
            if step == Step::Restarted
                && let Some(sound) = &self.sound
            {
                sound.prepare(self.timeline(|timeline| timeline.time(inner.movie.now())));
                self.play_sound(inner);
            }
            Ok(())
        })
    }

    /// 今の時刻のフレームまで進めてから、再生を止める。
    fn pause(&self, inner: &Inner) -> Result<(), Error> {
        self.update(inner)?;
        self.stop();
        Ok(())
    }

    /// `frame`に移る。再生中なら、そこから再生を続ける。`frame`は、フレームの数より小さくなければならない。
    fn seek(&self, inner: &Inner, frame: u64) -> Result<(), Error> {
        self.with_decoder(|decoder| {
            // 終わりまで再生した後も、音声の残りが鳴っていることがある。
            if let Some(sound) = &self.sound {
                sound.stop();
            }
            self.needs_seek.set(true);
            self.show(inner, decoder, frame)?;
            if self.timeline(|timeline| timeline.is_playing()) {
                let time = self.timeline(|timeline| timeline.rate().time_of(frame));
                self.start(inner, time, |timeline, now| timeline.seek(now, frame));
            } else {
                self.timeline(|timeline| timeline.seek(0, frame));
            }
            Ok(())
        })
    }

    /// 止まっている動画のフレームを、`frame_num`だけ進める。
    fn add_frame(&self, inner: &Inner, frame_num: u32) -> Result<(), Error> {
        let (frame, total, playing) =
            self.timeline(|timeline| (timeline.frame(), timeline.total(), timeline.is_playing()));
        if playing {
            return Err(MovieError::Playing.into());
        }
        let next = (u128::from(frame) + u128::from(frame_num)) % u128::from(total);
        // `total`より小さいので、桁は落ちない。
        let next = next as u64;
        self.with_decoder(|decoder| {
            if let Some(sound) = &self.sound {
                sound.stop();
            }
            if next < frame {
                self.needs_seek.set(true);
            }
            self.show(inner, decoder, next)?;
            self.timeline(|timeline| timeline.seek(0, next));
            Ok(())
        })
    }
}

/// 試験のための、画像を作る関数。フレームの番号と、直前に位置を合わせ直したかを受け取る。画像が変わらなければ`None`を返す。
#[cfg(feature = "testing")]
pub(crate) type FakeRead = Box<dyn FnMut(u64, bool) -> Option<BaseImage>>;

#[cfg(feature = "testing")]
struct FakeDecoder {
    read: FakeRead,
    sought: bool,
}

#[cfg(feature = "testing")]
impl MovieDecoder for FakeDecoder {
    fn seek(&mut self, _: u64) -> Result<(), MovieDecodeError> {
        self.sought = true;
        Ok(())
    }

    fn read(&mut self, frame: u64) -> Result<Option<BaseImage>, MovieDecodeError> {
        Ok((self.read)(frame, std::mem::take(&mut self.sought)))
    }
}

#[cfg(feature = "testing")]
impl Movie {
    /// 映像の復号を、`read`に替える。
    pub(crate) fn replace_decoder(&self, read: FakeRead) {
        *self.0.resource().decoder.borrow_mut() = Box::new(FakeDecoder {
            read,
            sought: false,
        });
    }
}

impl Inner {
    /// 再生中のすべての動画を、今の時刻のフレームまで進める。
    ///
    /// 失敗した動画があっても、残りの動画を進めてから、最初のエラーを返す。
    pub(crate) fn update_movies(&self) -> Result<(), Error> {
        let movies: Vec<_> = {
            let mut movies = self.movie.movies.borrow_mut();
            movies.retain(|movie| movie.upgrade().is_some());
            movies.iter().filter_map(WeakHandle::upgrade).collect()
        };
        let mut result = Ok(());
        for movie in &movies {
            let updated = match movie.resource().update(self) {
                // 復号の途中に呼ばれたコールバックから、呼ばれた。元の処理が、続きを行う。
                Err(Error::Movie(MovieError::Busy)) => Ok(()),
                updated => updated,
            };
            result = result.and(updated);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 右半分の赤をアルファにする() {
        // 5×2画素。幅が奇数なら、右端の1画素は使わない。
        let pixel = |x: u8, y: u8| [x, 10 + x, 20 + x + y * 50, 0xFF];
        let mut data = Vec::new();
        for y in 0..2 {
            data.extend((0..5).flat_map(|x| pixel(x, y)));
        }
        let image = BaseImage::from_raw(5, 2, ColorData::XRGB8, 20, data).unwrap();
        let image = right_image_alpha(&image).unwrap();
        assert_eq!((image.width(), image.height()), (2, 2));
        assert_eq!(image.color_data(), ColorData::ARGB8);
        assert_eq!(
            image.data(),
            [
                [0, 10, 20, 22],
                [1, 11, 21, 23],
                [0, 10, 70, 72],
                [1, 11, 71, 73]
            ]
            .as_flattened()
        );
    }

    #[test]
    fn 幅が1の映像の右半分は使えない() {
        let image = BaseImage::new(1, 1, ColorData::XRGB8).unwrap();
        assert!(matches!(
            right_image_alpha(&image),
            Err(ImageError::InvalidSize {
                width: 0,
                height: 1
            })
        ));
    }

    #[test]
    fn 待っている間は時刻が進まない() {
        let state = MovieState::default();
        state.clock.set(Some(1000));
        assert_eq!(state.now(), 1000);
        state.set_paused(false);
        state.set_paused(true);
        state.clock.set(Some(1500));
        // 待っている間は、繰り返し呼ばれる。
        state.set_paused(true);
        assert_eq!(state.now(), 1000);
        state.clock.set(Some(3000));
        state.set_paused(false);
        assert_eq!(state.now(), 1000);
        state.clock.set(Some(3200));
        assert_eq!((state.now(), state.clock()), (1200, 3200));
        state.set_paused(true);
        state.clock.set(Some(3300));
        state.set_paused(false);
        assert_eq!(state.now(), 1200);
    }

    #[test]
    fn エラーの文にファイルの名前を含める() {
        let source = OsError::new("ReadSample", windows::Win32::Foundation::E_FAIL);
        let error = |path| MovieError::Decode {
            path,
            source: source.clone().into(),
        };
        assert_eq!(
            error(Some("a.mp4".into())).to_string(),
            "動画`a.mp4`を復号できません"
        );
        assert_eq!(error(None).to_string(), "動画を復号できません");
    }
}
