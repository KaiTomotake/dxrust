//! Ogg Vorbisファイルのコメント。

use std::path::Path;

use dxrust_codec::vorbis::{self, OggComment};

use crate::{Dx, Error};

/// Ogg Vorbisファイルの情報を調べる関数です。
impl Dx {
    /// Ogg Vorbisファイルのコメントを、書かれた順に返します。`GetOggCommentNum`と`GetOggComment`に当たります。
    ///
    /// コメントがなければ、空の配列を返します。複数の音をつないだファイルでは、最初の音のコメントを返します。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let comments = dx.ogg_comments("music.ogg")?;
    /// if let Some(title) = comments
    ///     .iter()
    ///     .find(|comment| comment.name.eq_ignore_ascii_case("TITLE"))
    /// {
    ///     println!("{}", title.comment);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - ファイルを開けないときは[`FileError`](crate::FileError)。
    /// - 音のデータを扱えないときは[`SoundDataError`](crate::SoundDataError)。Ogg Vorbisファイルでないときは
    ///   [`UnknownFileFormat`](crate::SoundDataError::UnknownFileFormat)、ヘッダーが壊れて
    ///   いるときは[`InvalidOgg`](crate::SoundDataError::InvalidOgg)、Vorbisの版が新しいときは
    ///   [`UnsupportedOgg`](crate::SoundDataError::UnsupportedOgg)、読み取りに失敗したときは
    ///   [`Read`](crate::SoundDataError::Read)になります。
    pub fn ogg_comments(&self, path: impl AsRef<Path>) -> Result<Vec<OggComment>, Error> {
        Ok(vorbis::read_comments(self.file_read_open(path)?)?)
    }
}
