//! `Dx`のスレッド以外でも使える、ファイルと画像を読む処理。
//!
//! 非同期読み込みでは、読み込みを始めたときの設定[`LoadSettings`]を、作業スレッドに渡す。

use std::{
    cell::RefCell,
    fmt,
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use dxrust_codec::image::{self as codec, GraphImage, ImageFileError, LoadImageOptions};
use dxrust_core::{BaseImage, Error as CoreError, FileError, FileInfo, FileRead, StreamFunction};

use crate::{Dx, Error, UserGraphLoadFunction, com::Com, image_wic};

/// 読み込みに使う設定の写し。
#[derive(Clone)]
pub(crate) struct LoadSettings {
    stream_function: Arc<dyn StreamFunction>,
    graph_load_functions: Vec<Arc<dyn UserGraphLoadFunction>>,
}

/// ファイルと画像を読む処理。呼び出したスレッドだけで使う。
pub(crate) struct Loader {
    settings: LoadSettings,
    com: Rc<Com>,
    /// `Dx`のスレッドで、ログに出力する文。
    logs: RefCell<Vec<String>>,
}

impl Dx {
    pub(crate) fn load_settings(&self) -> LoadSettings {
        LoadSettings {
            stream_function: self.stream_function_copy(),
            graph_load_functions: self.user_graph_load_functions(),
        }
    }

    /// このスレッドで読むための値を作る。
    pub(crate) fn loader(&self) -> Loader {
        Loader::new(self.load_settings(), self.enter().com())
    }

    /// 読み込みの間に記録した文を、ログに出力する。
    pub(crate) fn write_logs(&self, logs: Vec<String>) {
        for text in logs {
            // ログに書けなくても、読み込んだものは使えるので、続ける。
            let _ = self.log_file_fmt_add(format_args!("{text}"));
        }
    }

    /// 別のスレッドで開くパス。後でカレントディレクトリが変わっても、同じファイルを指すようにする。
    ///
    /// 利用者の読み込み方法では、フルパスにできない名前を使うことがあるため、そのまま渡す。
    pub(crate) fn async_load_path(&self, path: &Path) -> PathBuf {
        if self.stream_function_default() {
            self.full_path_or_same(path)
        } else {
            path.to_owned()
        }
    }

    /// `path`のフルパス。独自の読み込み関数だけが扱える、フルパスにできない名前は、そのまま返す。
    pub(crate) fn full_path_or_same(&self, path: &Path) -> PathBuf {
        self.convert_full_path(path, None)
            .unwrap_or_else(|_| path.to_owned())
    }
}

impl Loader {
    pub(crate) fn new(settings: LoadSettings, com: Rc<Com>) -> Self {
        Self {
            settings,
            com,
            logs: RefCell::default(),
        }
    }

    /// ログに出力する文を記録する。
    pub(crate) fn log(&self, text: fmt::Arguments<'_>) {
        self.logs.borrow_mut().push(text.to_string());
    }

    pub(crate) fn take_logs(&self) -> Vec<String> {
        self.logs.take()
    }

    pub(crate) fn file_read_open(&self, path: &Path) -> Result<FileRead, Error> {
        let stream = (self.settings.stream_function)
            .open(path)
            .map_err(|error| FileError::open(path, error))?;
        Ok(FileRead::new(stream)?)
    }

    pub(crate) fn file_read_fully_load(&self, path: &Path) -> Result<Vec<u8>, Error> {
        Ok(self.file_read_open(path)?.fully_load()?)
    }

    pub(crate) fn file_read_create_info(&self, pattern: &Path) -> Result<Vec<FileInfo>, Error> {
        (self.settings.stream_function)
            .find(pattern)
            .and_then(Iterator::collect)
            .map_err(|error| FileError::find(pattern, error).into())
    }

    /// `directory`を基準にした`name`のファイルを読む。ファイルを開けなければ、内側の`Err`を返す。
    ///
    /// `directory`が`None`なら、`name`は、そのまま開けるパスでなければならない。
    pub(crate) fn read_file_in(
        &self,
        name: &Path,
        directory: Option<&Path>,
    ) -> Result<Result<Vec<u8>, FileError>, Error> {
        let path = match directory {
            // 独自の読み込み関数だけが扱える、フルパスにできない名前は、そのまま使う。
            Some(directory) => dxrust_core::convert_full_path(name, directory)
                .unwrap_or_else(|_| directory.join(name)),
            None => name.to_owned(),
        };
        match self.file_read_fully_load(&path) {
            Ok(file_image) => Ok(Ok(file_image)),
            Err(Error::Core(CoreError::File(error @ FileError::Open { .. }))) => Ok(Err(error)),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn create_graph_image_to_mem(
        &self,
        file_image: &[u8],
        options: &LoadImageOptions,
    ) -> Result<GraphImage, Error> {
        let functions = &self.settings.graph_load_functions;
        let fallback = |data: &[u8], error| image_wic::load(&self.com, data, error);
        codec::create_graph_image_with(file_image, options, functions, fallback)
    }

    pub(crate) fn create_graph_image_to_file(
        &self,
        path: &Path,
        options: &LoadImageOptions,
    ) -> Result<GraphImage, Error> {
        self.create_graph_image_to_mem(&self.file_read_fully_load(path)?, options)
    }

    pub(crate) fn create_base_image_to_mem(
        &self,
        file_image: &[u8],
        options: &LoadImageOptions,
    ) -> Result<BaseImage, Error> {
        let image = self.create_graph_image_to_mem(file_image, options)?;
        Ok(image.into_base_image().map_err(ImageFileError::from)?)
    }

    pub(crate) fn create_base_image_to_file(
        &self,
        path: &Path,
        options: &LoadImageOptions,
    ) -> Result<BaseImage, Error> {
        self.create_base_image_to_mem(&self.file_read_fully_load(path)?, options)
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
        match self.create_base_image_to_file(&crate::image::alpha_mask_path(path), &options) {
            Ok(image) => Ok(Some(image)),
            Err(Error::Core(CoreError::File(FileError::Open { source, .. })))
                if source.kind() == io::ErrorKind::NotFound =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
}
