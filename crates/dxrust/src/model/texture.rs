//! モデルのテクスチャの情報と、画像の差し替え、追加、読み込み。

mod loader;

use std::{
    cell::{Ref, RefMut},
    path::{Path, PathBuf},
};

use dxrust_core::{Error as CoreError, FileError};
use dxrust_model::{AddressMode, FilterMode, Texture};

pub(super) use self::loader::{ImageFiles, PreparedTexture, TextureLoader};
use super::{Model, draw::check_index};
use crate::{
    AsyncLoad,
    AsyncLoadTask,
    DrawMode,
    Dx,
    Error,
    Graph,
    TextureAddressMode,
    graphics::{
        GraphSupport,
        filter_draw_mode,
        to_address_mode,
        to_filter_mode,
        to_texture_address_mode,
    },
    loader::Loader,
};

/// モデルのテクスチャに使う画像。
#[derive(Clone)]
pub(super) enum ModelTexture {
    /// 画像がない。読み込まない設定のときと、テクスチャにファイルの名前がないとき。
    None,
    /// ファイルから作った画像。
    Loaded {
        graph: Graph,
        /// 半透明の画素があるか。
        semi_trans: bool,
        /// 開けず、白い画像で代用したファイル。
        missing: ImageFiles,
    },
    /// モデルを作るときに、利用者が渡した画像。
    User(Graph),
}

impl ModelTexture {
    /// 別のモデルに使う値を作る。ファイルから作った画像は複製し、利用者が渡した画像は共有する。
    pub(super) fn duplicate(&self, dx: &Dx) -> Result<Self, Error> {
        Ok(match self {
            Self::None => Self::None,
            Self::Loaded {
                graph,
                semi_trans,
                missing,
            } => Self::Loaded {
                graph: dx.clone_graph(graph)?,
                semi_trans: *semi_trans,
                missing: *missing,
            },
            Self::User(graph) => Self::User(graph.clone()),
        })
    }

    fn graph(&self) -> Option<&Graph> {
        match self {
            Self::None => None,
            Self::Loaded { graph, .. } | Self::User(graph) => Some(graph),
        }
    }

    /// 半透明の画像か。利用者が渡した画像は、画素を調べずに、アルファチャンネルを持つかで決める。
    fn is_semi_trans(&self) -> bool {
        match self {
            Self::None => false,
            Self::Loaded { semi_trans, .. } => *semi_trans,
            Self::User(graph) => graph.has_alpha_channel(),
        }
    }
}

/// [`Dx::set_model_texture_graph`]で設定した画像。
#[derive(Clone)]
struct UserGraph {
    graph: Graph,
    semi_trans: bool,
}

/// モデルごとの、テクスチャの現在の値。原典の`MV1_TEXTURE`に当たる。
#[derive(Clone)]
pub(super) struct TextureState {
    pub(super) info: Texture,
    image: ModelTexture,
    /// あれば、`image`の代わりに使う。
    user: Option<UserGraph>,
}

impl TextureState {
    pub(super) fn new(info: Texture, image: ModelTexture) -> Self {
        Self {
            info,
            image,
            user: None,
        }
    }

    pub(super) fn graph(&self) -> Option<&Graph> {
        match &self.user {
            Some(user) => Some(&user.graph),
            None => self.image.graph(),
        }
    }

    pub(super) fn is_semi_trans(&self) -> bool {
        match &self.user {
            Some(user) => user.semi_trans,
            None => self.image.is_semi_trans(),
        }
    }

    /// 色の画像が、開けなかったファイルの代わりの、白い画像か。
    pub(super) fn is_missing(&self) -> bool {
        match (&self.user, &self.image) {
            (None, ModelTexture::Loaded { missing, .. }) => missing.color,
            _ => false,
        }
    }

    /// 読み込めている画像のファイル。
    fn loaded_files(&self) -> ImageFiles {
        match &self.image {
            ModelTexture::Loaded { missing, .. } => ImageFiles {
                color: !missing.color,
                alpha: !missing.alpha,
            },
            ModelTexture::None | ModelTexture::User(_) => ImageFiles::default(),
        }
    }
}

/// [`Dx::add_model_texture`]で加えるテクスチャの設定です。
#[derive(Debug, Clone, PartialEq)]
pub struct ModelTextureOptions {
    /// 色の画像のファイルのパス。`None`なら、アルファの画像だけを使い、色は白にします。
    pub color_file_path: Option<String>,
    /// アルファの画像のファイルのパス。`None`なら、色の画像の名前に`_a`を付けたファイルを探します。
    pub alpha_file_path: Option<String>,
    /// U座標とV座標が、0から1の範囲の外にあるときの扱い。
    pub address_mode: (TextureAddressMode, TextureAddressMode),
    /// 画像を拡大、縮小するときの画素の選び方。
    pub filter_mode: DrawMode,
    /// 色の画像を、高さを表す画像とみなして、法線マップに変えるときの、隣の画素との距離。変えないなら`None`。
    /// [`Dx::set_model_texture_bump_image`]と同じです。
    pub bump_image: Option<f32>,
    /// 画像の上下と左右を反転するか。
    pub reverse: bool,
    /// 32ビットのBMPで、すべての画素のアルファが0のとき、不透明とみなすか。
    pub bmp32_all_zero_alpha_to_xrgb8: bool,
}

impl Default for ModelTextureOptions {
    /// 画像を繰り返し、[`DrawMode::Anisotropic`]で補間し、色を変えない設定です。ファイルのパスはありません。
    fn default() -> Self {
        Self {
            color_file_path: None,
            alpha_file_path: None,
            address_mode: (TextureAddressMode::Wrap, TextureAddressMode::Wrap),
            filter_mode: DrawMode::Anisotropic,
            bump_image: None,
            reverse: false,
            bmp32_all_zero_alpha_to_xrgb8: false,
        }
    }
}

/// 画像のファイルを持たず、画像を繰り返すテクスチャ。
pub(super) fn new_texture(name: &str) -> Texture {
    Texture {
        name: name.to_owned(),
        color_file_path: None,
        alpha_file_path: None,
        bump_image_next_pixel_length: None,
        address_mode_u: AddressMode::Wrap,
        address_mode_v: AddressMode::Wrap,
        filter_mode: FilterMode::Anisotropic,
        reverse: false,
        bmp32_all_zero_alpha_to_xrgb8: false,
        scale: [1.0, 1.0],
    }
}

const TEXTURE_INDEX: &str = "texture_index";

fn check_bump_image(next_pixel_length: Option<f32>) -> Result<(), CoreError> {
    if next_pixel_length.is_none_or(|length| length.is_finite() && length >= 0.0) {
        return Ok(());
    }
    let reason = "隣の画素との距離は、0以上の有限の値にしてください";
    Err(CoreError::invalid_argument("bump_image", reason))
}

impl Dx {
    /// `texture_index`番目のテクスチャの現在の値を返す。
    fn model_texture<'a>(
        &'a self,
        model: &'a Model,
        texture_index: usize,
    ) -> Result<Ref<'a, TextureState>, Error> {
        let textures = model.0.get(self.enter())?.textures.borrow();
        check_index(TEXTURE_INDEX, texture_index, textures.len())?;
        Ok(Ref::map(textures, |textures| &textures[texture_index]))
    }

    /// `texture_index`番目のテクスチャの現在の値を、書き換えられるようにして返す。
    fn model_texture_mut<'a>(
        &'a self,
        model: &'a Model,
        texture_index: usize,
    ) -> Result<RefMut<'a, TextureState>, Error> {
        let textures = model.0.get(self.enter())?.textures.borrow_mut();
        check_index(TEXTURE_INDEX, texture_index, textures.len())?;
        Ok(RefMut::map(textures, |textures| {
            &mut textures[texture_index]
        }))
    }

    /// `directory`(`None`なら、現在のフォルダー)を基準に、テクスチャの画像を読み込む。
    fn load_model_texture_image(
        &self,
        directory: Option<&Path>,
        texture: &Texture,
        required: ImageFiles,
    ) -> Result<ModelTexture, Error> {
        let support = self.graph_support()?;
        let directory = (directory.map(Path::to_owned)).or_else(|| self.file_current_dir());
        let loader = self.loader();
        let prepared = load_texture_in(&loader, &support, directory.as_deref(), texture, required);
        self.write_logs(loader.take_logs());
        prepared?.texture(self)
    }

    /// ファイルのパスの基準になる、現在のフォルダー。独自の読み込み関数が対応していなければ、`None`を返す。
    fn file_current_dir(&self) -> Option<PathBuf> {
        self.stream_function().current_dir().ok()
    }

    /// テクスチャの情報を変え、画像を読み込み直す。失敗したら、何も変えない。
    ///
    /// `changed`のファイルか、今まで開けていたファイルを開けなければ、`Error`にする。
    fn reload_model_texture(
        &self,
        model: &Model,
        texture_index: usize,
        changed: ImageFiles,
        change: impl FnOnce(&mut Texture),
    ) -> Result<(), Error> {
        let texture = self.model_texture(model, texture_index)?;
        let loaded = texture.loaded_files();
        let mut info = texture.info.clone();
        drop(texture);
        change(&mut info);
        let required = ImageFiles {
            color: changed.color || loaded.color,
            alpha: changed.alpha || loaded.alpha,
        };
        let base = &model.0.get(self.enter())?.base;
        let has_file = info.color_file_path.is_some() || info.alpha_file_path.is_some();
        // 読み込む間は、利用者の読み込み関数が動くことがあるため、借用を残さない。
        let image = has_file
            .then(|| self.load_model_texture_image(base.directory(), &info, required))
            .transpose()?;
        let mut texture = self.model_texture_mut(model, texture_index)?;
        let is_user = matches!(texture.image, ModelTexture::User(_));
        texture.info = info;
        let old = match image {
            Some(image) => Some(std::mem::replace(&mut texture.image, image)),
            // モデルを作るときに渡した画像は、ファイルに関係なく使い続ける。
            None if is_user => None,
            None => Some(std::mem::replace(&mut texture.image, ModelTexture::None)),
        };
        // 画像の破棄は、利用者の作成元を破棄することがあるため、借用を終えてから行う。
        drop(texture);
        drop(old);
        Ok(())
    }

    /// テクスチャを加え、その番号を返す。
    fn push_model_texture(&self, model: &Model, texture: TextureState) -> Result<usize, Error> {
        let mut textures = model.0.get(self.enter())?.textures.borrow_mut();
        textures.push(texture);
        Ok(textures.len() - 1)
    }
}

/// 3Dモデルのテクスチャの関数です。
///
/// 材質は、テクスチャの番号で画像を指定します。番号は0から始まります。
/// 材質が使うテクスチャは、[`Dx::set_model_material_diffuse_map_texture`]などで変えます。
///
/// どの設定も、`model`だけに働きます。同じデータを共有する、[`Dx::duplicate_model`]で作ったモデルには影響しません。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// let player = dx.load_model("player.mv1")?;
/// // 服の画像だけを差し替える。
/// let clothes = dx.load_model_texture("clothes2.png")?;
/// for index in 0..dx.model_texture_num(&player)? {
///     if dx.model_texture_name(&player, index)? == "clothes" {
///         dx.set_model_texture_graph(&player, index, &clothes, false)?;
///     }
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `texture_index`番目のテクスチャがないとき: [`CoreError::InvalidArgument`]
impl Dx {
    /// テクスチャの数を返します。`MV1GetTextureNum`に当たります。
    #[doc(alias = "MV1GetTextureNum")]
    pub fn model_texture_num(&self, model: &Model) -> Result<usize, Error> {
        Ok(model.0.get(self.enter())?.textures.borrow().len())
    }

    /// テクスチャの名前を返します。`MV1GetTextureName`に当たります。
    #[doc(alias = "MV1GetTextureName")]
    pub fn model_texture_name(&self, model: &Model, texture_index: usize) -> Result<String, Error> {
        let texture = self.model_texture(model, texture_index)?;
        Ok(texture.info.name.clone())
    }

    /// 色の画像のファイルを変え、画像を読み込みます。`MV1SetTextureColorFilePath`に当たります。
    ///
    /// パスは、モデルのファイルがあるフォルダーを基準にします。ファイルから読み込んでいないモデルでは、現在のフォルダーが基準です。
    /// `None`なら、色の画像を使いません。
    ///
    /// [`Dx::set_model_texture_graph`]で画像を設定していれば、その画像を使い続けます。
    ///
    /// # Errors
    ///
    /// ファイルを開けないときは[`FileError`]、画像を作れないときは[`Dx::load_graph`]と同じエラーも返します。
    /// どちらの場合も、設定は変わりません。
    #[doc(alias = "MV1SetTextureColorFilePath")]
    #[doc(alias = "MV1SetTextureColorFilePathWithStrLen")]
    pub fn set_model_texture_color_file_path(
        &self,
        model: &Model,
        texture_index: usize,
        path: Option<&str>,
    ) -> Result<(), Error> {
        let changed = ImageFiles {
            color: true,
            ..Default::default()
        };
        self.reload_model_texture(model, texture_index, changed, |info| {
            info.color_file_path = path.map(str::to_owned);
        })
    }

    /// 色の画像のファイルのパスを返します。`MV1GetTextureColorFilePath`に当たります。
    #[doc(alias = "MV1GetTextureColorFilePath")]
    pub fn model_texture_color_file_path(
        &self,
        model: &Model,
        texture_index: usize,
    ) -> Result<Option<String>, Error> {
        let texture = self.model_texture(model, texture_index)?;
        Ok(texture.info.color_file_path.clone())
    }

    /// アルファの画像のファイルを変え、画像を読み込みます。`MV1SetTextureAlphaFilePath`に当たります。
    ///
    /// 画像の赤の成分を、アルファにします。`None`なら、色の画像の名前に`_a`を付けたファイルを探し、なければ色の画像のアルファを使います。
    /// ほかは、[`Dx::set_model_texture_color_file_path`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::set_model_texture_color_file_path`]と同じです。
    #[doc(alias = "MV1SetTextureAlphaFilePath")]
    #[doc(alias = "MV1SetTextureAlphaFilePathWithStrLen")]
    pub fn set_model_texture_alpha_file_path(
        &self,
        model: &Model,
        texture_index: usize,
        path: Option<&str>,
    ) -> Result<(), Error> {
        let changed = ImageFiles {
            alpha: true,
            ..Default::default()
        };
        self.reload_model_texture(model, texture_index, changed, |info| {
            info.alpha_file_path = path.map(str::to_owned);
        })
    }

    /// アルファの画像のファイルのパスを返します。`MV1GetTextureAlphaFilePath`に当たります。
    #[doc(alias = "MV1GetTextureAlphaFilePath")]
    pub fn model_texture_alpha_file_path(
        &self,
        model: &Model,
        texture_index: usize,
    ) -> Result<Option<String>, Error> {
        let texture = self.model_texture(model, texture_index)?;
        Ok(texture.info.alpha_file_path.clone())
    }

    /// ファイルの画像の代わりに、`graph`を使います。`MV1SetTextureGraphHandle`に当たります。
    ///
    /// `semi_trans`は、半透明の画像として扱うかです。`true`なら、この画像をディフューズマップに使うメッシュを、
    /// 不透明なメッシュの後に描きます。
    ///
    /// 元に戻すには、[`Dx::reset_model_texture_graph`]を使います。
    ///
    /// # Errors
    ///
    /// 終了した[`Dx`]か別の[`Dx`]で作った`graph`を渡したときも、[`Error::HandleOwnerMismatch`]を返します。
    #[doc(alias = "MV1SetTextureGraphHandle")]
    pub fn set_model_texture_graph(
        &self,
        model: &Model,
        texture_index: usize,
        graph: &Graph,
        semi_trans: bool,
    ) -> Result<(), Error> {
        self.graph_size(graph)?;
        let user = UserGraph {
            graph: graph.clone(),
            semi_trans,
        };
        let old = (self.model_texture_mut(model, texture_index)?.user).replace(user);
        // 画像の破棄は、利用者の作成元を破棄することがあるため、借用を終えてから行う。
        drop(old);
        Ok(())
    }

    /// [`Dx::set_model_texture_graph`]の設定を取り消します。`MV1SetTextureGraphHandle`に-1を渡すことに当たります。
    pub fn reset_model_texture_graph(
        &self,
        model: &Model,
        texture_index: usize,
    ) -> Result<(), Error> {
        let old = self.model_texture_mut(model, texture_index)?.user.take();
        // 画像の破棄は、利用者の作成元を破棄することがあるため、借用を終えてから行う。
        drop(old);
        Ok(())
    }

    /// 描画に使っている画像を返します。`MV1GetTextureGraphHandle`に当たります。画像がなければ`None`を返します。
    #[doc(alias = "MV1GetTextureGraphHandle")]
    pub fn model_texture_graph(
        &self,
        model: &Model,
        texture_index: usize,
    ) -> Result<Option<Graph>, Error> {
        Ok(self.model_texture(model, texture_index)?.graph().cloned())
    }

    /// 画像の座標が0から1の範囲の外にあるときの扱いを、U座標、V座標の順に設定します。
    /// `MV1SetTextureAddressMode`に当たります。
    #[doc(alias = "MV1SetTextureAddressMode")]
    pub fn set_model_texture_address_mode(
        &self,
        model: &Model,
        texture_index: usize,
        u: TextureAddressMode,
        v: TextureAddressMode,
    ) -> Result<(), Error> {
        let info = &mut self.model_texture_mut(model, texture_index)?.info;
        info.address_mode_u = to_address_mode(u);
        info.address_mode_v = to_address_mode(v);
        Ok(())
    }

    /// 画像の座標が0から1の範囲の外にあるときの扱いを、U座標、V座標の順に返します。
    /// `MV1GetTextureAddressModeU`と`MV1GetTextureAddressModeV`に当たります。
    #[doc(alias = "MV1GetTextureAddressModeU")]
    #[doc(alias = "MV1GetTextureAddressModeV")]
    pub fn model_texture_address_mode(
        &self,
        model: &Model,
        texture_index: usize,
    ) -> Result<(TextureAddressMode, TextureAddressMode), Error> {
        let info = &self.model_texture(model, texture_index)?.info;
        Ok((
            to_texture_address_mode(info.address_mode_u),
            to_texture_address_mode(info.address_mode_v),
        ))
    }

    /// 画像の幅と高さを返します。`MV1GetTextureWidth`と`MV1GetTextureHeight`に当たります。画像がなければ`None`を返します。
    #[doc(alias = "MV1GetTextureWidth")]
    #[doc(alias = "MV1GetTextureHeight")]
    pub fn model_texture_size(
        &self,
        model: &Model,
        texture_index: usize,
    ) -> Result<Option<(u32, u32)>, Error> {
        let texture = self.model_texture(model, texture_index)?;
        texture
            .graph()
            .map(|graph| self.graph_size(graph))
            .transpose()
    }

    /// 半透明の画像として扱うかを返します。`MV1GetTextureSemiTransState`に当たります。
    ///
    /// ファイルから読み込んだ画像では、半透明の画素かアルファの画像があれば`true`です。
    /// [`Dx::set_model_texture_graph`]で設定した画像では、渡した値です。
    #[doc(alias = "MV1GetTextureSemiTransState")]
    pub fn model_texture_semi_trans_state(
        &self,
        model: &Model,
        texture_index: usize,
    ) -> Result<bool, Error> {
        Ok(self.model_texture(model, texture_index)?.is_semi_trans())
    }

    /// 色の画像を、高さを表す画像とみなして、法線マップに変えるかを設定し、画像を読み込み直します。
    /// `MV1SetTextureBumpImageFlag`と`MV1SetTextureBumpImageNextPixelLength`に当たります。
    ///
    /// `next_pixel_length`は、高さの最大値を1としたときの、隣の画素との距離です。小さいほど、凹凸が強くなります。
    /// `None`なら、変えずに使います。灰色でない画素がある画像は、すでに法線マップとみなし、変えません。
    ///
    /// ファイルの画像だけに働きます。[`Dx::load_model_from_mem`]で読み込んだモデルでも、渡した関数ではなく、
    /// 現在のフォルダーを基準にしたファイルから読み込みます。
    ///
    /// # Errors
    ///
    /// `next_pixel_length`が負か無限大か非数のときは[`CoreError::InvalidArgument`]、ファイルを開けないときは[`FileError`]、
    /// 画像を作れないときは[`Dx::load_graph`]と同じエラーも返します。どの場合も、設定は変わりません。
    /// 前に読み込んだときにも開けなかったファイルでは、エラーにせず、白い画像を使い続けます。
    #[doc(alias = "MV1SetTextureBumpImageFlag")]
    #[doc(alias = "MV1SetTextureBumpImageNextPixelLength")]
    pub fn set_model_texture_bump_image(
        &self,
        model: &Model,
        texture_index: usize,
        next_pixel_length: Option<f32>,
    ) -> Result<(), Error> {
        check_bump_image(next_pixel_length)?;
        self.reload_model_texture(model, texture_index, ImageFiles::default(), |info| {
            info.bump_image_next_pixel_length = next_pixel_length;
        })
    }

    /// [`Dx::set_model_texture_bump_image`]の設定を返します。
    /// `MV1GetTextureBumpImageFlag`と`MV1GetTextureBumpImageNextPixelLength`に当たります。
    #[doc(alias = "MV1GetTextureBumpImageFlag")]
    #[doc(alias = "MV1GetTextureBumpImageNextPixelLength")]
    pub fn model_texture_bump_image(
        &self,
        model: &Model,
        texture_index: usize,
    ) -> Result<Option<f32>, Error> {
        let texture = self.model_texture(model, texture_index)?;
        Ok(texture.info.bump_image_next_pixel_length)
    }

    /// 画像を拡大、縮小するときの画素の選び方を設定します。`MV1SetTextureSampleFilterMode`に当たります。
    ///
    /// [`Dx::set_model_sample_filter_mode`]で、モデル全体に設定していれば、その設定を使います。
    #[doc(alias = "MV1SetTextureSampleFilterMode")]
    pub fn set_model_texture_sample_filter_mode(
        &self,
        model: &Model,
        texture_index: usize,
        filter_mode: DrawMode,
    ) -> Result<(), Error> {
        let info = &mut self.model_texture_mut(model, texture_index)?.info;
        info.filter_mode = to_filter_mode(filter_mode);
        Ok(())
    }

    /// [`Dx::set_model_texture_sample_filter_mode`]の設定を返します。`MV1GetTextureSampleFilterMode`に当たります。
    #[doc(alias = "MV1GetTextureSampleFilterMode")]
    pub fn model_texture_sample_filter_mode(
        &self,
        model: &Model,
        texture_index: usize,
    ) -> Result<DrawMode, Error> {
        let texture = self.model_texture(model, texture_index)?;
        Ok(filter_draw_mode(texture.info.filter_mode))
    }

    /// 画像のファイルから、テクスチャを加え、その番号を返します。`MV1AddTexture`に当たります。
    ///
    /// ファイルのパスの基準は、[`Dx::set_model_texture_color_file_path`]と同じです。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::ModelTextureOptions;
    ///
    /// let player = dx.load_model("player.mv1")?;
    /// let options = ModelTextureOptions {
    ///     color_file_path: Some("normal.png".to_owned()),
    ///     ..Default::default()
    /// };
    /// let normal_map = dx.add_model_texture(&player, "normal", &options)?;
    /// dx.set_model_material_normal_map_texture(&player, 0, Some(normal_map))?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// ファイルを開けないときは[`FileError`]、`options`の`bump_image`が負か無限大か非数のときは[`CoreError::InvalidArgument`]、
    /// 画像を作れないときは[`Dx::load_graph`]と同じエラーも返します。どの場合も、テクスチャは増えません。
    #[doc(alias = "MV1AddTexture")]
    #[doc(alias = "MV1AddTextureWithStrLen")]
    pub fn add_model_texture(
        &self,
        model: &Model,
        name: &str,
        options: &ModelTextureOptions,
    ) -> Result<usize, Error> {
        check_bump_image(options.bump_image)?;
        let base = &model.0.get(self.enter())?.base;
        let info = Texture {
            name: name.to_owned(),
            color_file_path: options.color_file_path.clone(),
            alpha_file_path: options.alpha_file_path.clone(),
            bump_image_next_pixel_length: options.bump_image,
            address_mode_u: to_address_mode(options.address_mode.0),
            address_mode_v: to_address_mode(options.address_mode.1),
            filter_mode: to_filter_mode(options.filter_mode),
            reverse: options.reverse,
            bmp32_all_zero_alpha_to_xrgb8: options.bmp32_all_zero_alpha_to_xrgb8,
            scale: [1.0, 1.0],
        };
        let required = ImageFiles {
            color: true,
            alpha: true,
        };
        let image = self.load_model_texture_image(base.directory(), &info, required)?;
        self.push_model_texture(model, TextureState::new(info, image))
    }

    /// `graph`を使うテクスチャを加え、その番号を返します。`MV1AddTextureGraphHandle`に当たります。
    ///
    /// `semi_trans`は、半透明の画像として扱うかです。画像を繰り返し、[`DrawMode::Anisotropic`]で補間します。
    /// 変えるには、[`Dx::set_model_texture_address_mode`]と[`Dx::set_model_texture_sample_filter_mode`]を使います。
    ///
    /// # Errors
    ///
    /// 終了した[`Dx`]か別の[`Dx`]で作った`graph`を渡したときも、[`Error::HandleOwnerMismatch`]を返します。
    #[doc(alias = "MV1AddTextureGraphHandle")]
    pub fn add_model_texture_graph(
        &self,
        model: &Model,
        name: &str,
        graph: &Graph,
        semi_trans: bool,
    ) -> Result<usize, Error> {
        self.graph_size(graph)?;
        let texture = TextureState {
            info: new_texture(name),
            image: ModelTexture::None,
            user: Some(UserGraph {
                graph: graph.clone(),
                semi_trans,
            }),
        };
        self.push_model_texture(model, texture)
    }

    /// 3Dモデルに貼る画像を、ファイルから読み込みます。`MV1LoadTexture`に当たります。
    ///
    /// [`Dx::load_graph`]と違い、黒い画素を透過させず、縮小して描いてもきれいになるように、ミップマップを作ります。
    /// 名前が`.bmp`で終わる画像がなければ、`.bin`に変えた名前も探します。
    ///
    /// 読み込んだ画像は、[`Dx::set_model_texture_graph`]などに渡します。
    ///
    /// # Errors
    ///
    /// ファイルを開けないときは[`FileError`]、画像を作れないときは[`Dx::load_graph`]と同じエラーを返します。
    #[doc(alias = "MV1LoadTexture")]
    #[doc(alias = "MV1LoadTextureWithStrLen")]
    pub fn load_model_texture(&self, path: impl AsRef<Path>) -> Result<Graph, Error> {
        let path = path.as_ref();
        let texture = texture_of_file(path)?;
        loaded_graph(
            self.load_model_texture_image(None, &texture, COLOR_FILE)?,
            path,
        )
    }
}

/// 色の画像のファイルだけが要る設定。
const COLOR_FILE: ImageFiles = ImageFiles {
    color: true,
    alpha: false,
};

/// `path`の画像を使うテクスチャ。
fn texture_of_file(path: &Path) -> Result<Texture, Error> {
    let Some(color_file_path) = path.to_str() else {
        let error = std::io::ErrorKind::InvalidFilename.into();
        return Err(CoreError::from(FileError::open(path, error)).into());
    };
    Ok(Texture {
        color_file_path: Some(color_file_path.to_owned()),
        ..new_texture("")
    })
}

fn loaded_graph(texture: ModelTexture, path: &Path) -> Result<Graph, Error> {
    match texture {
        ModelTexture::Loaded { graph, .. } | ModelTexture::User(graph) => Ok(graph),
        // 色の画像のファイルがあれば、必ず画像ができる。
        ModelTexture::None => {
            let error = std::io::ErrorKind::NotFound.into();
            Err(CoreError::from(FileError::open(path, error)).into())
        }
    }
}

/// `directory`(`None`なら、名前をそのまま使う)を基準に、テクスチャの画像を読み込む。
pub(super) fn load_texture_in(
    loader: &Loader,
    support: &GraphSupport,
    directory: Option<&Path>,
    texture: &Texture,
    required: ImageFiles,
) -> Result<PreparedTexture, Error> {
    let mut read_file = |name: &Path| loader.read_file_in(name, directory);
    TextureLoader::new(loader, support, &mut read_file, required).load(texture)
}

impl AsyncLoad<'_> {
    /// [`Dx::load_model_texture`]の、別のスレッドで行う版です。
    pub fn load_model_texture(&self, path: impl AsRef<Path>) -> AsyncLoadTask<Graph> {
        let path = path.as_ref().to_owned();
        let prepared =
            texture_of_file(&path).and_then(|texture| Ok((self.dx.graph_support()?, texture)));
        let directory = self.dx.file_current_dir();
        self.start(
            prepared,
            move |loader, (support, texture)| {
                load_texture_in(loader, &support, directory.as_deref(), &texture, COLOR_FILE)
            },
            move |dx, prepared| loaded_graph(prepared.texture(dx)?, &path),
        )
    }
}
