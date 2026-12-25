//! MP3ファイルのタグ。

use std::path::Path;

use dxrust_codec::id3::{self, Mp3TagInfo};
use dxrust_core::FileError;

use crate::{Dx, Error};

/// MP3ファイルの情報を調べる関数です。
impl Dx {
    /// MP3ファイルに書かれた、曲名やジャケットの画像などの情報(ID3タグ)を返します。`GetMP3TagInfo`に当たります。
    ///
    /// ID3v2と、ファイルの終わりにあるID3v1を読みます。同じ項目が両方にあれば、ID3v2のものを使います。
    /// どちらのタグもなければ`None`を返します。MP3ファイルかどうかは確かめません。
    ///
    /// ジャケットの画像は、JPEGやPNGなどのファイルの内容のまま返します。画像にするには、[`Dx::create_graph`]に渡します。
    ///
    /// ```no_run
    /// use dxrust::GraphOptions;
    ///
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// if let Some(tag) = dx.mp3_tag_info("music.mp3")? {
    ///     println!("{}", tag.title.as_deref().unwrap_or("(曲名なし)"));
    ///     if let Some(picture) = &tag.picture {
    ///         let jacket = dx.create_graph(picture, &GraphOptions::default())?;
    ///     }
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// ファイルを開けないときと、読めないときは[`FileError`]。
    pub fn mp3_tag_info(&self, path: impl AsRef<Path>) -> Result<Option<Mp3TagInfo>, Error> {
        let mut file = self.file_read_open(path)?;
        Ok(id3::read_tag(&mut file).map_err(|error| FileError::io("ファイルの読み込み", error))?)
    }
}
