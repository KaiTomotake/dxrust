//! モデルの非同期読み込み。

use std::path::{Path, PathBuf};

use dxrust_model::{LoadModelOptions, ModelData, Texture};

use super::{
    Model,
    ModelBase,
    make_missing_tangents,
    motion::{load_model_file, load_model_mem},
    not_found,
    texture::{ImageFiles, PreparedTexture, TextureLoader, load_texture_in},
};
use crate::{AsyncLoad, AsyncLoadTask, Dx, Error, graphics::GraphSupport};

/// 作業スレッドで用意した、モデルの作成に使う値。
struct PreparedModel {
    data: ModelData,
    textures: Vec<PreparedTexture>,
    directory: Option<PathBuf>,
    use_pack_draw: bool,
}

impl PreparedModel {
    fn new(
        mut data: ModelData,
        directory: Option<PathBuf>,
        options: &LoadModelOptions,
        mut load_texture: impl FnMut(&Texture) -> Result<PreparedTexture, Error>,
    ) -> Result<Self, Error> {
        let textures = data
            .textures()
            .iter()
            .map(|texture| {
                if options.texture_load {
                    load_texture(texture)
                } else {
                    Ok(PreparedTexture::None)
                }
            })
            .collect::<Result<_, _>>()?;
        make_missing_tangents(&mut data);
        Ok(Self {
            data,
            textures,
            directory,
            use_pack_draw: options.use_pack_draw,
        })
    }

    fn model(self, dx: &Dx) -> Result<Model, Error> {
        let textures = self
            .textures
            .into_iter()
            .map(|texture| texture.texture(dx))
            .collect::<Result<_, _>>()?;
        let base = ModelBase::new(self.data, textures, self.directory, self.use_pack_draw);
        Ok(Model::new(dx.enter(), base))
    }
}

/// 3Dモデルの読み込みと複製です。
///
/// モデルのデータのほかに、テクスチャの画像、一緒に使うVMDファイル、読み込むときの物理演算の計算も、別のスレッドで行います。
impl AsyncLoad<'_> {
    /// [`Dx::load_model`]の、別のスレッドで行う版です。
    pub fn load_model(&self, path: impl AsRef<Path>) -> AsyncLoadTask<Model> {
        self.load_model_with_options(path, &LoadModelOptions::default())
    }

    /// [`Dx::load_model_with_options`]の、別のスレッドで行う版です。
    pub fn load_model_with_options(
        &self,
        path: impl AsRef<Path>,
        options: &LoadModelOptions,
    ) -> AsyncLoadTask<Model> {
        let path = path.as_ref();
        let full_path = self.dx.full_path_or_same(path);
        let directory = full_path.parent().unwrap_or(Path::new("")).to_owned();
        let path = self.dx.async_load_path(path);
        self.start(
            self.prepare_model(options),
            move |loader, (support, options)| {
                let data = load_model_file(loader, &path, &options)?;
                PreparedModel::new(data, Some(directory.clone()), &options, |texture| {
                    let files = ImageFiles::default();
                    load_texture_in(loader, &support, Some(&directory), texture, files)
                })
            },
            |dx, prepared| prepared.model(dx),
        )
    }

    /// [`Dx::load_model_from_mem`]の、別のスレッドで行う版です。
    ///
    /// `read_file`は、別のスレッドで呼びます。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::LoadModelOptions;
    ///
    /// let file_image = dx.file_read_fully_load("model/player.mv1")?;
    /// let player = dx.async_load().load_model_from_mem(
    ///     file_image,
    ///     |name| std::fs::read(std::path::Path::new("texture").join(name)).ok(),
    ///     &LoadModelOptions::default(),
    /// );
    /// let player = dx.wait_handle_async_load(player)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn load_model_from_mem(
        &self,
        file_image: impl Into<Vec<u8>>,
        mut read_file: impl FnMut(&Path) -> Option<Vec<u8>> + Send + 'static,
        options: &LoadModelOptions,
    ) -> AsyncLoadTask<Model> {
        let file_image = file_image.into();
        self.start(
            self.prepare_model(options),
            move |loader, (support, options)| {
                let data = load_model_mem(loader, &file_image, &mut read_file, &options)?;
                let mut read_file =
                    |name: &Path| Ok(read_file(name).ok_or_else(|| not_found(name)));
                let files = ImageFiles::default();
                let mut textures = TextureLoader::new(loader, &support, &mut read_file, files);
                PreparedModel::new(data, None, &options, |texture| textures.load(texture))
            },
            |dx, prepared| prepared.model(dx),
        )
    }

    /// [`Dx::duplicate_model`]を、[`Dx::process_message`]の中で行います。
    pub fn duplicate_model(&self, model: &Model) -> AsyncLoadTask<Model> {
        let model = model.clone();
        self.defer(move |dx| dx.duplicate_model(&model))
    }

    /// [`Dx::create_clone_model`]を、[`Dx::process_message`]の中で行います。
    pub fn create_clone_model(&self, model: &Model) -> AsyncLoadTask<Model> {
        let model = model.clone();
        self.defer(move |dx| dx.create_clone_model(&model))
    }

    /// 引数を確かめ、作業スレッドに渡す設定を作る。
    fn prepare_model(
        &self,
        options: &LoadModelOptions,
    ) -> Result<(GraphSupport, LoadModelOptions), Error> {
        self.dx.check_create_model(options)?;
        let anim_file_path = options.anim_file_path.as_deref();
        let options = LoadModelOptions {
            anim_file_path: anim_file_path.map(|path| self.dx.async_load_path(path)),
            ..options.clone()
        };
        Ok((self.dx.graph_support()?, options))
    }
}
