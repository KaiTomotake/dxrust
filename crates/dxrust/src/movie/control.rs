//! 動画の再生の操作と、状態の取得。

use std::rc::Rc;

use dxrust_core::{BaseImage, ColorData, MIN_VOLUME, PlayType, clamp_volume};

use super::{Movie, MovieError, Player};
use crate::{CoreError, Dx, Error};

/// 100ナノ秒の単位で表した1ミリ秒。
const MILLI_SECOND: u64 = 10_000;

impl Movie {
    /// 再生の状態を読む。
    fn read<T>(&self, dx: &Dx, action: impl FnOnce(&Player) -> T) -> Result<T, Error> {
        let player = self.0.get(dx.enter())?.player.borrow();
        Ok(action(&player))
    }
}

/// 動画の再生を操作する関数です。
///
/// 再生中の動画は、[`Dx::process_message`]を呼ぶたびに、経過した時間のフレームまで進みます。
/// フレームの番号は、最初のフレームを0とします。
///
/// どの関数も、別の[`Dx`]で作った動画を渡したときは[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// 動画を、今の位置から再生します。`PlayMovieToGraph`に当たります。
    ///
    /// すぐに戻り、終わるのを待ちません。[`PlayType::Normal`]は[`PlayType::Back`]と同じです。
    /// 終わるまで待つには、[`Dx::play_movie`]を使います。
    /// [`PlayType::Loop`]では、最後のフレームの次に、最初のフレームに戻ります。
    ///
    /// すでに再生中なら、何もしません。終わりまで再生した動画をもう一度再生するときは、先に
    /// [`Dx::seek_movie_to_graph`]で先頭に戻します。
    pub fn play_movie_to_graph(&self, movie: &Movie, play_type: PlayType) -> Result<(), Error> {
        let inner = self.enter();
        movie.0.get(inner)?.with_player(|player| {
            if !player.is_playing() {
                let looping = play_type == PlayType::Loop;
                player.timeline.play(inner.movie.now(), looping);
                player.play_sound(&inner.movie);
            }
            Ok(())
        })
    }

    /// 動画の再生を止めます。`PauseMovieToGraph`に当たります。
    ///
    /// 今の時刻のフレームまで進めてから止めます。続きから再生するには[`Dx::play_movie_to_graph`]を呼びます。
    ///
    /// # Errors
    ///
    /// 今のフレームを復号できないときは[`MovieError::Decode`]。この場合も、再生は止まります。
    pub fn pause_movie_to_graph(&self, movie: &Movie) -> Result<(), Error> {
        let inner = self.enter();
        let movie = movie.0.get(inner)?;
        movie.update(inner)?;
        movie.with_player(|player| {
            player.stop();
            Ok(())
        })
    }

    /// 止まっている動画のフレームを、`frame_num`だけ進めます。`AddMovieFrameToGraph`に当たります。
    ///
    /// 最後のフレームを過ぎると、最初のフレームに戻って数えます。
    ///
    /// # Errors
    ///
    /// - 再生中なら[`MovieError::Playing`]。
    /// - 復号できないときは[`MovieError::Decode`]。
    pub fn add_movie_frame_to_graph(&self, movie: &Movie, frame_num: u32) -> Result<(), Error> {
        let inner = self.enter();
        let movie = movie.0.get(inner)?;
        // `with_player`の中で失敗すると、再生が止まる。
        if movie.player.borrow().is_playing() {
            return Err(MovieError::Playing.into());
        }
        movie.with_player(|player| {
            let (frame, total) = (player.timeline.frame(), player.timeline.total());
            // フレームの数で割った余りは、和が桁あふれしないほど小さい。
            let next = (frame + u64::from(frame_num) % total) % total;
            if next < frame {
                let result = player.decoder.seek(next);
                result.map_err(|source| movie.decode_error(source))?;
            }
            movie.show(inner, player, next)?;
            player.timeline.seek(0, next);
            Ok(())
        })
    }

    /// 動画の再生位置を、ミリ秒で設定します。`SeekMovieToGraph`に当たります。
    ///
    /// その時刻に表示するフレームの始まりに移ります。再生中なら、そこから再生を続けます。
    ///
    /// # Errors
    ///
    /// - `time`が動画の長さ以上なら[`CoreError::InvalidArgument`]。位置は変わりません。
    /// - 復号できないときは[`MovieError::Decode`]。このとき、再生は止まります。
    pub fn seek_movie_to_graph(&self, movie: &Movie, time: u64) -> Result<(), Error> {
        let rate = movie.read(self, |player| player.timeline.rate())?;
        self.seek_movie(
            movie,
            "time",
            rate.frame_at(time.saturating_mul(MILLI_SECOND)),
        )
    }

    /// 動画の再生位置を、フレームの番号で設定します。`SeekMovieToGraphToFrame`に当たります。
    ///
    /// 再生中なら、そこから再生を続けます。
    ///
    /// # Errors
    ///
    /// - `frame`がフレームの数以上なら[`CoreError::InvalidArgument`]。位置は変わりません。
    /// - 復号できないときは[`MovieError::Decode`]。このとき、再生は止まります。
    pub fn seek_movie_to_graph_to_frame(&self, movie: &Movie, frame: u64) -> Result<(), Error> {
        self.seek_movie(movie, "frame", frame)
    }

    fn seek_movie(&self, movie: &Movie, name: &'static str, frame: u64) -> Result<(), Error> {
        if frame >= movie.read(self, |player| player.timeline.total())? {
            return Err(
                CoreError::invalid_argument(name, "動画の終わりより前にしてください").into(),
            );
        }
        let inner = self.enter();
        movie.0.get(inner)?.seek(inner, frame)
    }

    /// 動画の再生の速度を設定します。`SetPlaySpeedRateMovieToGraph`に当たります。
    ///
    /// 1.0が元の速度です。音声は、速度に合わせて高さも変わります。
    ///
    /// # Errors
    ///
    /// `speed_rate`が0以下か、無限大か、非数なら[`CoreError::InvalidArgument`]。
    pub fn set_play_speed_rate_movie_to_graph(
        &self,
        movie: &Movie,
        speed_rate: f64,
    ) -> Result<(), Error> {
        if !(speed_rate > 0.0 && speed_rate.is_finite()) {
            let reason = "0より大きい有限の値にしてください";
            return Err(CoreError::invalid_argument("speed_rate", reason).into());
        }
        let inner = self.enter();
        movie.0.get(inner)?.with_player(|player| {
            player.timeline.set_speed(inner.movie.now(), speed_rate);
            if let Some(sound) = &player.sound {
                sound.set_speed(speed_rate);
            }
            Ok(())
        })
    }

    /// 再生中の動画を、今の時刻のフレームまで進めます。`UpdateMovieToGraph`に当たります。
    ///
    /// [`Dx::process_message`]を呼んでいれば、呼ぶ必要はありません。
    ///
    /// # Errors
    ///
    /// 復号できないときは[`MovieError::Decode`]。このとき、再生は止まります。
    pub fn update_movie_to_graph(&self, movie: &Movie) -> Result<(), Error> {
        let inner = self.enter();
        movie.0.get(inner)?.update(inner)
    }
}

/// 動画の状態を調べる関数です。
///
/// 再生中の動画では、最後に[`Dx::process_message`]か[`Dx::update_movie_to_graph`]を呼んだ時点の値を返します。
///
/// どの関数も、別の[`Dx`]で作った動画を渡したときは[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// 動画が再生中かを返します。`GetMovieStateToGraph`に当たります。
    ///
    /// 繰り返さない動画は、最後のフレームを表示する時間が過ぎると、再生中でなくなります。
    pub fn movie_state_to_graph(&self, movie: &Movie) -> Result<bool, Error> {
        movie.read(self, Player::is_playing)
    }

    /// 動画の再生位置を、ミリ秒で返します。`TellMovieToGraph`に当たります。
    ///
    /// 今のフレームを表示し始める時刻です。1未満は切り捨てます。
    pub fn tell_movie_to_graph(&self, movie: &Movie) -> Result<u64, Error> {
        movie.read(self, |player| {
            let timeline = &player.timeline;
            timeline.rate().milli_seconds_of(timeline.frame())
        })
    }

    /// 動画の再生位置を、フレームの番号で返します。`TellMovieToGraphToFrame`に当たります。
    pub fn tell_movie_to_graph_to_frame(&self, movie: &Movie) -> Result<u64, Error> {
        movie.read(self, |player| player.timeline.frame())
    }

    /// 動画のフレームの数を返します。`GetMovieTotalFrameToGraph`に当たります。
    ///
    /// ファイルに記録された長さとフレームレートから求めます。
    pub fn movie_total_frame_to_graph(&self, movie: &Movie) -> Result<u64, Error> {
        movie.read(self, |player| player.timeline.total())
    }

    /// 1フレームの時間を、マイクロ秒で返します。`GetOneFrameTimeMovieToGraph`に当たります。
    ///
    /// 1未満は切り捨てます。
    pub fn one_frame_time_movie_to_graph(&self, movie: &Movie) -> Result<u64, Error> {
        movie.read(self, |player| {
            player.timeline.rate().one_frame_micro_seconds()
        })
    }

    /// 再生中に画像を最後に更新した時刻を、ミリ秒で返します。`GetLastUpdateTimeMovieToGraph`に当たります。
    ///
    /// [`now_count`](crate::now_count)と同じ時点から数えます。まだ更新していなければ`None`を返します。
    pub fn last_update_time_movie_to_graph(&self, movie: &Movie) -> Result<Option<u64>, Error> {
        movie.read(self, |player| player.last_update.map(|time| time / 1000))
    }

    /// 今のフレームの、映像の全体の画像を返します。`GetMovieBaseImageToGraph`に当たります。
    ///
    /// 2つ目の値は、前にこの関数を呼んだ後に、画像が変わったかを表します。初めて呼んだときは`true`です。
    ///
    /// 画像の形式は[`ColorData::XRGB8`]です。[`OpenMovieOptions::color_a8r8g8b8`]によってアルファがある動画では
    /// [`ColorData::ARGB8`]です。[`OpenMovieOptions::right_image_alpha`]を設定した動画でも、右半分を含みます。
    ///
    /// [`OpenMovieOptions::color_a8r8g8b8`]: crate::OpenMovieOptions::color_a8r8g8b8
    /// [`OpenMovieOptions::right_image_alpha`]: crate::OpenMovieOptions::right_image_alpha
    pub fn movie_base_image_to_graph(&self, movie: &Movie) -> Result<(Rc<BaseImage>, bool), Error> {
        let mut player = movie.0.get(self.enter())?.player.borrow_mut();
        let updated = std::mem::take(&mut player.image_updated);
        Ok((Rc::clone(&player.image), updated))
    }

    /// 今のフレームの画像を、アルファを持つ形式で返します。`GetFullColorImage`に当たります。
    ///
    /// [`Movie::graph`]の画像と同じ大きさで、同じ画素を持ちます。アルファがない動画では、アルファは255です。
    pub fn full_color_image(&self, movie: &Movie) -> Result<BaseImage, Error> {
        let movie = movie.0.get(self.enter())?;
        let image = movie.graph_image(&movie.player.borrow().image)?;
        let mut full = BaseImage::new(image.width(), image.height(), ColorData::ARGB8)?;
        image.blt(&mut full, 0, 0);
        Ok(full)
    }
}

/// 動画の音量の関数です。
///
/// 音量の表し方は、音の関数([`Dx::set_volume_sound_mem`]など)と同じです。
/// `set_…`は、100分の1デシベルを単位とし、0を無音、10000を元の音の大きさとします。
/// `change_…`は、0を無音、255を元の音の大きさとします。
///
/// 音声がない動画にも設定でき、設定した値を返します。
/// どの関数も、別の[`Dx`]で作った動画を渡したときは[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// 動画の音量を、100分の1デシベルで設定します。`SetMovieVolumeToGraph`に当たります。
    pub fn set_movie_volume_to_graph(&self, volume: u32, movie: &Movie) -> Result<(), Error> {
        self.set_movie_volume(clamp_volume(volume), movie)
    }

    /// 動画の音量を、255を元の音の大きさとして設定します。`ChangeMovieVolumeToGraph`に当たります。
    pub fn change_movie_volume_to_graph(&self, volume: u32, movie: &Movie) -> Result<(), Error> {
        self.set_movie_volume(self.volume_curve().volume(volume), movie)
    }

    fn set_movie_volume(&self, volume: i32, movie: &Movie) -> Result<(), Error> {
        movie.0.get(self.enter())?.with_player(|player| {
            player.volume = volume;
            if let Some(sound) = &player.sound {
                sound.set_volume(volume);
            }
            Ok(())
        })
    }

    /// 動画の音量を、100分の1デシベルで返します。`GetMovieVolumeToGraph`に当たります。
    pub fn movie_volume_to_graph(&self, movie: &Movie) -> Result<u32, Error> {
        movie.read(self, |player| (player.volume - MIN_VOLUME).unsigned_abs())
    }

    /// 動画の音量を、255を元の音の大きさとして返します。`GetMovieVolumeToGraph2`に当たります。
    pub fn movie_volume_to_graph2(&self, movie: &Movie) -> Result<u32, Error> {
        let curve = self.volume_curve();
        movie.read(self, |player| curve.volume_to_255(player.volume))
    }
}
