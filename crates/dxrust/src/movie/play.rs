//! 1つの動画を、終わるまで画面に表示する処理。

use std::path::Path;

use dxrust_core::{PlayType, Rect};

use super::Movie;
use crate::{CheckInput, CoreError, DrawScreen, Dx, Error, graphics::ignore_device_lost};

/// [`Dx::play_movie`]の再生を、利用者が中断できるかを表します。DxLibの`DX_MOVIEPLAYTYPE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MoviePlayType {
    /// 終わりまで再生します。
    #[doc(alias = "DX_MOVIEPLAYTYPE_NORMAL")]
    Normal,
    /// キー、ジョイパッド、マウスのボタンのどれかを押すと、再生を終えます。
    #[doc(alias = "DX_MOVIEPLAYTYPE_BCANCEL")]
    BCancel,
}

/// 画面の中央に、`rate`倍に拡大した動画を置く範囲。`i32`に収まらなければ`None`。
fn centered(screen: (u32, u32), size: (u32, u32), rate: u32) -> Option<Rect> {
    let range = |screen: u32, size: u32| {
        let size = i64::from(size.checked_mul(rate)?);
        // 画面からはみ出すときの端数は、負の無限大の向きに丸める。
        let start = (i64::from(screen) - size) >> 1;
        Some((
            i32::try_from(start).ok()?,
            i32::try_from(start + size).ok()?,
        ))
    };
    let (left, right) = range(screen.0, size.0)?;
    let (top, bottom) = range(screen.1, size.1)?;
    Some(Rect::new(left, top, right, bottom))
}

impl Dx {
    /// 動画ファイルを、終わるまで画面の中央に表示します。`PlayMovie`に当たります。
    ///
    /// `ex_rate`は、表示する大きさの倍率です。動画の外側は、背景色で塗りつぶします。
    ///
    /// 再生する間、裏画面に描き、[`Dx::screen_flip`]と[`Dx::process_message`]を呼びます。
    /// `process_message`が`false`を返したときは、再生を終えます。戻る前に、描画先を元に戻します。
    ///
    /// [`MoviePlayType::BCancel`]では、ウィンドウがアクティブな間にキーかマウスのボタンを押すか、ジョイパッドを操作すると、
    /// 再生を終えます。
    /// 呼んだときに押されていたものは、すべて離した後に押したときに判定します。
    ///
    /// # Errors
    ///
    /// - `ex_rate`が0か、表示する範囲を`i32`で表せないときは[`CoreError::InvalidArgument`]。
    /// - 動画を開けないときは、[`Dx::open_movie_to_graph`]と同じエラー。
    /// - 途中で失敗したときは、その原因。[`MoviePlayType::BCancel`]では、入力を使わない設定のときと、
    ///   状態を取得できないジョイパッドがあり、ほかに何も入力されていないときも失敗します。
    ///   この場合も、描画先を元に戻します。
    #[doc(alias = "PlayMovieWithStrLen")]
    pub fn play_movie(
        &self,
        path: impl AsRef<Path>,
        ex_rate: u32,
        play_type: MoviePlayType,
    ) -> Result<(), Error> {
        let invalid = |reason| CoreError::invalid_argument("ex_rate", reason);
        self.enter();
        if ex_rate == 0 {
            return Err(invalid("1以上にしてください").into());
        }
        let movie = self.open_movie_to_graph(path)?;
        let size = self.graph_size(movie.graph())?;
        let previous = self.draw_screen();
        let result = self.set_draw_screen(DrawScreen::Back).and_then(|()| {
            let rect = centered(self.draw_screen_size(), size, ex_rate)
                .ok_or_else(|| invalid("表示する範囲が大きすぎます"))?;
            self.show_movie(&movie, rect, play_type)
        });
        drop(movie);
        result.and(self.set_draw_screen(previous))
    }

    /// `movie`を、終わるか、中断されるまで表示する。
    fn show_movie(&self, movie: &Movie, rect: Rect, play_type: MoviePlayType) -> Result<(), Error> {
        let hit = || match play_type {
            MoviePlayType::Normal => Ok(false),
            MoviePlayType::BCancel => {
                (self.check_hit_key_all(CheckInput::ALL)).map(|input| input.is_some())
            }
        };
        let mut released = !hit()?;
        self.play_movie_to_graph(movie, PlayType::Back)?;
        while self.movie_state_to_graph(movie)? {
            let drawn = self
                .clear_draw_screen()
                .and_then(|()| self.draw_extend_graph(rect, movie.graph(), false));
            ignore_device_lost(drawn)?;
            self.screen_flip()?;
            if !self.process_message()? {
                break;
            }
            let pressed = hit()?;
            if pressed && released && self.window_active_flag() {
                break;
            }
            released |= !pressed;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 画面の中央の範囲を求める() {
        assert_eq!(
            centered((640, 480), (100, 51), 2),
            Some(Rect::new(220, 189, 420, 291))
        );
        // (5 - 8) >> 1 は-2。
        assert_eq!(centered((5, 7), (8, 2), 1), Some(Rect::new(-2, 2, 6, 4)));
        assert_eq!(centered((640, 480), (100, 100), u32::MAX), None);
        assert_eq!(centered((640, 480), (1, 1), u32::MAX), None);
        assert_eq!(centered((640, 480), (1, 2), 1 << 31), None);
    }
}
