//! 画像ファイルの読み込みと保存。

use std::{
    cell::RefCell,
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use dxrust_codec::image::{self as codec, GraphImage, ImageFileError, LoadImageOptions};
use dxrust_core::{BaseImage, Error as CoreError, FileError, ImageData, TextureImage};

use crate::{Dx, Error, UserGraphLoadFunction, app::Inner};

type SharedFunction = Arc<dyn UserGraphLoadFunction>;

#[derive(Default)]
pub(crate) struct ImageState {
    /// 利用者が登録した読み込み関数。登録した順に使う。
    load_functions: RefCell<Vec<SharedFunction>>,
}

impl Inner {
    /// 利用者が登録した読み込み関数を手放す。終了処理で呼ぶ。
    pub(crate) fn release_user_graph_load_functions(&self) {
        let functions = self.image.load_functions.take();
        for function in functions {
            self.panics.catch(|| drop(function));
        }
    }
}

impl Dx {
    /// 画像ファイルを読み込み、画素を操作できるイメージを作ります。`CreateBaseImageToFile`に当たります。
    ///
    /// BMP、TGA、DDS、「BGRA」で始まるARGB画像、「DBIM」で始まる基本イメージと、
    /// [`Dx::add_user_graph_load_function`]で登録した形式を読めます。
    /// 圧縮形式は展開し、ミップマップとキューブマップからは、最初の面の最も大きい画像を取り出します。
    /// そのまま読むには[`Dx::create_graph_image_to_file`]を使います。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::LoadImageOptions;
    ///
    /// let image = dx.create_base_image_to_file("player.bmp", &LoadImageOptions::default())?;
    /// println!("左上の色は{:?}です", image.get_pixel(0, 0)?);
    /// dx.save_base_image_to_dds("player.dds", &image)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - ファイルを読めないとき: [`FileError`]
    /// - 対応する形式でないとき: [`ImageFileError::UnknownFormat`]
    /// - 内容が途中で終わるか不正なとき、対応していない機能を使うとき、メモリが足りないとき: その原因を表す
    ///   [`ImageFileError`]
    /// - BC7のとき: [`ImageError::UnsupportedFormat`](crate::ImageError::UnsupportedFormat)
    #[doc(alias = "CreateBaseImage")]
    #[doc(alias = "CreateBaseImageToFile")]
    #[doc(alias = "SetUseConvertNormalFormatLoad")]
    pub fn create_base_image_to_file(
        &self,
        path: impl AsRef<Path>,
        options: &LoadImageOptions,
    ) -> Result<BaseImage, Error> {
        self.create_base_image_to_mem(&self.file_read_fully_load(path)?, options)
    }

    /// メモリにある画像ファイルの内容から、画素を操作できるイメージを作ります。`CreateBaseImageToMem`に当たります。
    ///
    /// 読める形式は[`Dx::create_base_image_to_file`]と同じです。
    ///
    /// # Errors
    ///
    /// ファイルの読み込みを除き、[`Dx::create_base_image_to_file`]と同じです。
    #[doc(alias = "CreateBaseImage")]
    #[doc(alias = "CreateBaseImageToMem")]
    pub fn create_base_image_to_mem(
        &self,
        file_image: &[u8],
        options: &LoadImageOptions,
    ) -> Result<BaseImage, Error> {
        let image = self.create_graph_image_to_mem(file_image, options)?;
        Ok(image.into_base_image().map_err(ImageFileError::from)?)
    }

    /// 画像ファイルを、圧縮形式、ミップマップ、キューブマップを保ったまま読み込みます。
    ///
    /// [`LoadImageOptions`]の変換が必要な場合だけ、最初の面の最も大きい画像を展開した[`BaseImage`]になります。
    ///
    /// # Errors
    ///
    /// 変換が必要ないBC7を読めることを除き、[`Dx::create_base_image_to_file`]と同じです。
    #[doc(alias = "CreateGraphImage")]
    #[doc(alias = "CreateGraphImageOrDIBGraph")]
    pub fn create_graph_image_to_file(
        &self,
        path: impl AsRef<Path>,
        options: &LoadImageOptions,
    ) -> Result<GraphImage, Error> {
        self.create_graph_image_to_mem(&self.file_read_fully_load(path)?, options)
    }

    /// メモリにある画像ファイルの内容を、圧縮形式、ミップマップ、キューブマップを保ったまま読み込みます。
    ///
    /// # Errors
    ///
    /// ファイルの読み込みを除き、[`Dx::create_graph_image_to_file`]と同じです。
    #[doc(alias = "CreateGraphImage")]
    #[doc(alias = "CreateGraphImageType2")]
    pub fn create_graph_image_to_mem(
        &self,
        file_image: &[u8],
        options: &LoadImageOptions,
    ) -> Result<GraphImage, Error> {
        let functions = self.user_graph_load_functions();
        Ok(codec::create_graph_image(file_image, options, &functions)?)
    }

    /// 画像ファイルと、対になるアルファマスクのファイルを読み込みます。`CreateGraphImage_plus_Alpha`に当たります。
    ///
    /// アルファマスクは、名前の拡張子の前に`_a`を付けたファイルです。`player.bmp`なら`player_a.bmp`になります。
    /// ファイルがなければ、2つ目の値は`None`です。[`AlphaSource::Mask`](crate::AlphaSource::Mask)などで使います。
    /// アルファマスクには、`options`のうち`reverse`だけを適用します。
    ///
    /// メモリにある画像では、[`Dx::create_graph_image_to_mem`]を2回呼びます。
    ///
    /// # Errors
    ///
    /// - 画像ファイルを読めないとき: [`Dx::create_graph_image_to_file`]と同じエラー
    /// - アルファマスクのファイルがあるのに読めないとき: [`Dx::create_base_image_to_file`]と同じエラー
    #[doc(alias = "CreateGraphImage_plus_Alpha")]
    pub fn create_graph_image_plus_alpha(
        &self,
        path: impl AsRef<Path>,
        options: &LoadImageOptions,
    ) -> Result<(GraphImage, Option<BaseImage>), Error> {
        let path = path.as_ref();
        let image = self.create_graph_image_to_file(path, options)?;
        Ok((image, self.create_alpha_mask(path, options)?))
    }

    /// `path`と対になるアルファマスクを読む。ファイルがなければ`None`を返す。
    pub(crate) fn create_alpha_mask(
        &self,
        path: &Path,
        options: &LoadImageOptions,
    ) -> Result<Option<BaseImage>, Error> {
        let options = LoadImageOptions {
            reverse: options.reverse,
            ..Default::default()
        };
        match self.create_base_image_to_file(alpha_mask_path(path), &options) {
            Ok(image) => Ok(Some(image)),
            Err(Error::Core(CoreError::File(FileError::Open { source, .. })))
                if source.kind() == io::ErrorKind::NotFound =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// 画像ファイルの幅と高さを返します。`GetImageSize_File`に当たります。
    ///
    /// 画素のデータは調べません。途中で終わっているファイルでも成功することがあります。
    ///
    /// # Errors
    ///
    /// ファイルを読めないか、画像の大きさが分からないときに、[`Dx::create_graph_image_to_file`]と同じエラーを返します。
    #[doc(alias = "GetImageSize_File")]
    pub fn image_size_file(&self, path: impl AsRef<Path>) -> Result<(u32, u32), Error> {
        self.image_size_mem(&self.file_read_fully_load(path)?)
    }

    /// メモリにある画像ファイルの幅と高さを返します。`GetImageSize_Mem`に当たります。
    ///
    /// # Errors
    ///
    /// ファイルの読み込みを除き、[`Dx::image_size_file`]と同じです。
    #[doc(alias = "GetImageSize_Mem")]
    pub fn image_size_mem(&self, file_image: &[u8]) -> Result<(u32, u32), Error> {
        let functions = self.user_graph_load_functions();
        Ok(codec::image_size(file_image, &functions)?)
    }

    /// 画像の読み込み関数を登録します。`AddUserGraphLoadFunction4`に当たります。
    ///
    /// 画像を読み込むすべての関数が、組み込みの形式より先に、登録した順に試します。
    /// 数に制限はありません。[`Dx`]の終了時に手放します。
    ///
    /// # Errors
    ///
    /// 同じ`Arc`がすでに登録されていれば、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "AddUserGraphLoadFunction4")]
    pub fn add_user_graph_load_function(
        &self,
        function: Arc<dyn UserGraphLoadFunction>,
    ) -> Result<(), Error> {
        let mut functions = self.enter().image.load_functions.borrow_mut();
        if functions.iter().any(|other| Arc::ptr_eq(other, &function)) {
            return Err(CoreError::invalid_argument("function", "すでに登録されています").into());
        }
        functions.push(function);
        Ok(())
    }

    /// 画像の読み込み関数の登録を取り消します。`SubUserGraphLoadFunction4`に当たります。
    ///
    /// `function`には、登録した`Arc`の複製を渡します。
    ///
    /// # Errors
    ///
    /// 登録されていなければ、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "SubUserGraphLoadFunction4")]
    pub fn sub_user_graph_load_function(
        &self,
        function: &Arc<dyn UserGraphLoadFunction>,
    ) -> Result<(), Error> {
        let mut functions = self.enter().image.load_functions.borrow_mut();
        let index = functions
            .iter()
            .position(|other| Arc::ptr_eq(other, function))
            .ok_or(CoreError::invalid_argument(
                "function",
                "登録されていません",
            ))?;
        // 呼び出し側も同じ`Arc`を持っているため、ここで利用者の`Drop`は動かない。
        functions.remove(index);
        Ok(())
    }

    /// イメージをBMPファイルに保存します。`SaveBaseImageToBmp`に当たります。
    ///
    /// パレットを持つ形式は8ビット、ほかの形式は24ビットで保存します。アルファは保存しません。
    /// 同じ名前のファイルがあれば上書きします。
    ///
    /// # Errors
    ///
    /// - ファイルを書き込めないとき: [`ImageFileError::Save`]。途中まで書いたファイルが残ることがあります。
    /// - ファイルの大きさが4GiB以上になるとき: [`ImageFileError::Unsupported`]
    /// - 変換するためのメモリが足りないとき: [`ImageFileError::Image`]
    #[doc(alias = "SaveBaseImageToBmp")]
    pub fn save_base_image_to_bmp<D: ImageData>(
        &self,
        path: impl AsRef<Path>,
        image: &BaseImage<D>,
    ) -> Result<(), Error> {
        self.enter();
        save(path.as_ref(), &codec::bmp::encode(image)?)
    }

    /// イメージをDDSファイルに保存します。`SaveBaseImageToDds`に当たります。
    ///
    /// 画素の形式は変えません。ただし、パレットを持つ形式は、アルファを使うなら
    /// [`ColorData::ARGB8`](crate::ColorData::ARGB8)、使わなければ
    /// [`ColorData::XRGB8`](crate::ColorData::XRGB8)に変換します。
    /// 同じ名前のファイルがあれば上書きします。
    ///
    /// # Errors
    ///
    /// - ファイルを書き込めないとき: [`ImageFileError::Save`]。途中まで書いたファイルが残ることがあります。
    /// - 成分が3つで、1成分が8ビットでない[`ColorData::Channels`](crate::ColorData::Channels)のとき:
    ///   [`ImageFileError::Unsupported`]
    /// - メモリが足りないとき: [`ImageFileError::Image`]
    #[doc(alias = "SaveBaseImageToDds")]
    pub fn save_base_image_to_dds<D: ImageData>(
        &self,
        path: impl AsRef<Path>,
        image: &BaseImage<D>,
    ) -> Result<(), Error> {
        self.enter();
        save(path.as_ref(), &codec::dds::encode(image)?)
    }

    /// 圧縮形式、ミップマップ、キューブマップを含むイメージを、そのままDDSファイルに保存します。
    ///
    /// # Errors
    ///
    /// [`Dx::save_base_image_to_dds`]と同じです。
    #[doc(alias = "SaveBaseImageToDds")]
    pub fn save_texture_image_to_dds(
        &self,
        path: impl AsRef<Path>,
        image: &TextureImage,
    ) -> Result<(), Error> {
        self.enter();
        save(path.as_ref(), &codec::dds::encode_texture(image)?)
    }

    /// 登録された読み込み関数の複製。関数の中から登録を変えられるように、借用を残さない。
    fn user_graph_load_functions(&self) -> Vec<SharedFunction> {
        self.enter().image.load_functions.borrow().clone()
    }
}

fn save(path: &Path, data: &[u8]) -> Result<(), Error> {
    std::fs::write(path, data).map_err(|error| ImageFileError::save(path, error).into())
}

/// 拡張子の前に`_a`を付けた名前。
fn alpha_mask_path(path: &Path) -> PathBuf {
    let mut name = OsString::from(path.file_stem().unwrap_or_default());
    name.push("_a");
    if let Some(extension) = path.extension() {
        name.push(".");
        name.push(extension);
    }
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn アルファマスクの名前を作る() {
        for (path, expected) in [
            ("player.bmp", "player_a.bmp"),
            ("data/絵.1.tga", "data/絵.1_a.tga"),
            ("player", "player_a"),
            // フォルダーの名前の点は、拡張子ではない。
            ("data.1/player", "data.1/player_a"),
            ("..\\player.dds", "..\\player_a.dds"),
        ] {
            assert_eq!(alpha_mask_path(Path::new(path)), Path::new(expected));
        }
    }
}
