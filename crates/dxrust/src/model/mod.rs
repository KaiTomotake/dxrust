//! 3Dモデル。
//!
//! モデルのデータと形式ごとの読み書きは、OSに依存しない`dxrust-model`にある。ここでは、ファイルの読み込み、
//! テクスチャの作成、ハンドルを扱う。モデルの機能を追加する作業単位は、このディレクトリに独立したファイルを作る。

mod animation;
mod collision;
mod control;
mod draw;
mod frame;
mod load;
mod material;
mod mesh;
mod motion;
mod physics;
mod reference_mesh;
mod shape;
mod texture;
mod triangle_list;

use std::{
    cell::{Cell, OnceCell, RefCell},
    fmt,
    path::{Path, PathBuf},
    rc::Rc,
};

use dxrust_core::{Error as CoreError, FileError, math::MatrixD};
use dxrust_model::{
    AnimKeySetTable,
    DrawMaterial,
    FrameMatrix,
    LayerBlendType,
    LoadModelOptions,
    Material,
    MaterialLayer,
    MeshDrawMaterial,
    ModelData,
    ModelError,
    SaveMv1Options,
    SaveXOptions,
    SourceCorner,
    SourceFace,
    SourceFrame,
    SourceMesh,
    SourceModel,
    Texture,
    save_mv1,
    save_x,
};

pub use self::{
    animation::AttachedAnim,
    control::MeshCategory,
    material::ModelMaterialType,
    reference_mesh::ModelReferenceMeshOptions,
    texture::ModelTextureOptions,
    triangle_list::{ModelTriangleListVertex, ModelVertexType},
};
use self::{
    animation::ModelAnimation,
    control::ModelState,
    frame::FrameState,
    material::MaterialStates,
    motion::{load_model_file, load_model_mem},
    physics::PhysicsState,
    reference_mesh::ModelReferences,
    shape::ModelShapes,
    texture::{
        ImageFiles,
        ModelTexture,
        PreparedTexture,
        TextureLoader,
        TextureState,
        load_texture_in,
        new_texture,
    },
};
use crate::{
    ColorF,
    ColorU8,
    Dx,
    Error,
    Graph,
    MaterialParam,
    Vector,
    app::Inner,
    graphics::ModelBuffers,
    handle::{Handle, HandleType, Resource},
    loader::Loader,
};

/// 3Dモデルです。DxLibのモデルハンドルに当たります。
///
/// [`Dx::load_model`]などで作ります。`clone`で複製した値は、同じ1つのモデルを表します。
/// 別のモデルとして扱う値を作るには、[`Dx::duplicate_model`]か[`Dx::create_clone_model`]を使います。
///
/// すべての値を破棄すると、モデルを解放します。`MV1DeleteModel`と`MV1InitModel`に当たる関数はありません。
#[derive(Clone)]
#[doc(alias = "MV1DeleteModel")]
#[doc(alias = "MV1InitModel")]
pub struct Model(Handle<ModelResource>);

impl fmt::Debug for Model {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Model").finish_non_exhaustive()
    }
}

/// モデルの資源。モデルごとに変わる状態を持つ。原典の`MV1_MODEL`に当たる。
struct ModelResource {
    base: Rc<ModelBase>,
    state: Cell<ModelState>,
    /// フレームごとに設定した値。
    frames: RefCell<Vec<FrameState>>,
    /// メッシュごとに設定した値。
    meshes: RefCell<Vec<MeshDrawMaterial>>,
    /// 取り付けたアニメーション。
    animation: RefCell<ModelAnimation>,
    shapes: RefCell<ModelShapes>,
    /// `base`の材質と同じ順に並ぶ、材質の現在の値。
    materials: RefCell<MaterialStates>,
    /// テクスチャの現在の値。`base`のテクスチャの後に、このモデルに加えたテクスチャが並ぶ。
    textures: RefCell<Vec<TextureState>>,
    /// 参照用メッシュと、当たり判定の情報。
    references: RefCell<ModelReferences>,
    physics: RefCell<PhysicsState>,
}

impl ModelResource {
    /// `index`番目のフレームの、描画に使う行列の決め方。物理演算の結果は含まない。
    ///
    /// `frames`は`self.frames`の内容、`locals`は`self.locals`の結果。
    fn frame_matrix(frames: &[FrameState], locals: &[MatrixD], index: usize) -> FrameMatrix {
        let FrameState {
            user_local_matrix,
            user_local_world_matrix,
            ..
        } = frames[index];
        match (user_local_matrix, user_local_world_matrix) {
            (Some(local), _) => FrameMatrix::Local(local),
            (None, Some(matrix)) => FrameMatrix::LocalWorld(matrix),
            (None, None) => FrameMatrix::Local(locals[index]),
        }
    }

    /// `physics`があれば、それを、フレームの座標をワールド座標に変える行列にする。
    fn frame_matrix_with(
        frames: &[FrameState],
        locals: &[MatrixD],
        physics: Option<MatrixD>,
        index: usize,
    ) -> FrameMatrix {
        physics.map_or_else(
            || Self::frame_matrix(frames, locals, index),
            FrameMatrix::LocalWorld,
        )
    }

    /// すべてのフレームの、フレームの座標をワールド座標に変える行列。`data`は`self.base.data`の内容。
    fn frame_matrices(&self, data: &ModelData) -> Vec<MatrixD> {
        let physics = &*self.physics.borrow();
        let matrices = self.frame_matrices_with(data, |_| None);
        if physics.is_used(&matrices) {
            self.frame_matrices_with(data, |index| physics.result(index))
        } else {
            matrices
        }
    }

    /// `physics`が値を返すフレームでは、その行列を、フレームの座標をワールド座標に変える行列にする。
    fn frame_matrices_with(
        &self,
        data: &ModelData,
        physics: impl Fn(usize) -> Option<MatrixD>,
    ) -> Vec<MatrixD> {
        let frames = &*self.frames.borrow();
        let locals = &*self.locals(data);
        let model = self.state.get().transform.local_world_matrix();
        data.frame_matrices(
            |index| Self::frame_matrix_with(frames, locals, physics(index), index),
            &model,
        )
    }

    /// `index`番目のフレームの、フレームの座標をワールド座標に変える行列。
    fn frame_local_world_matrix(&self, data: &ModelData, index: usize) -> MatrixD {
        let physics = &*self.physics.borrow();
        if physics.needs_check() {
            let matrices = self.frame_matrices_with(data, |_| None);
            if !physics.is_used(&matrices) {
                return matrices[index];
            }
        }
        let frames = &*self.frames.borrow();
        let locals = &*self.locals(data);
        let model = self.state.get().transform.local_world_matrix();
        data.frame_local_world_matrix(
            index,
            |index| Self::frame_matrix_with(frames, locals, physics.result(index), index),
            &model,
        )
    }

    /// すべてのメッシュの、モデル、フレーム、メッシュに設定した値を合わせたもの。`data`は`self.base.data`の内容。
    fn mesh_draw_materials(&self, data: &ModelData) -> Vec<MeshDrawMaterial> {
        let frames = self.frames.borrow();
        data.mesh_draw_materials(
            &self.state.get().material,
            |index| frames[index].material,
            &self.meshes.borrow(),
        )
    }

    /// `meshes`の番号のメッシュのどれかに、半透明の部分があるか。`data`は`self.base.data`の内容。
    fn has_semi_trans(&self, data: &ModelData, meshes: impl IntoIterator<Item = usize>) -> bool {
        let draw_materials = self.mesh_draw_materials(data);
        let materials = &self.materials.borrow().materials;
        let textures = self.textures.borrow();
        meshes.into_iter().any(|mesh| {
            data.mesh_semi_trans_state(mesh, materials, &draw_materials[mesh], |texture| {
                textures[texture].is_semi_trans()
            })
        })
    }
}

/// 法線マップを使うモデルの頂点に、接線がなければ加える。
fn make_missing_tangents(data: &mut ModelData) {
    let materials = data.materials();
    if (materials.iter()).any(|material| !material.normal_layers.is_empty()) {
        data.make_missing_tangents();
    }
}

fn not_found(name: &Path) -> FileError {
    FileError::open(name, std::io::ErrorKind::NotFound.into())
}

/// 複製したモデルが共有する部分。原典の`MV1_MODEL_BASE`に当たる。
///
/// 材質とテクスチャは、読み込んだ直後の内容。描画には、モデルごとの`ModelResource`の値を使う。
struct ModelBase {
    /// 利用者の関数を呼ぶ間や、値を返した後まで、借用を残さない。
    data: RefCell<ModelData>,
    /// `data`のテクスチャと同じ順に並ぶ。
    textures: Vec<ModelTexture>,
    /// テクスチャの画像のパスの基準になるフォルダー。`None`なら、現在のフォルダー。
    directory: Option<PathBuf>,
    /// 1回の命令で複数のモデルを描く準備をするか。
    use_pack_draw: bool,
    /// `data`の頂点から作ったバッファ。頂点を変えたら、作り直させる。
    buffers: ModelBuffers,
    /// アニメーションのキーの番号の表。最初に使うときに作る。キーは、読み込んだ後に変わらない。
    key_set_table: OnceCell<AnimKeySetTable>,
}

impl ModelBase {
    fn new(
        mut data: ModelData,
        textures: Vec<ModelTexture>,
        directory: Option<PathBuf>,
        use_pack_draw: bool,
    ) -> Rc<Self> {
        make_missing_tangents(&mut data);
        Rc::new(Self {
            data: RefCell::new(data),
            textures,
            directory,
            use_pack_draw,
            buffers: ModelBuffers::default(),
            key_set_table: OnceCell::new(),
        })
    }

    fn directory(&self) -> Option<&Path> {
        self.directory.as_deref()
    }
}

impl Resource for ModelResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::Model);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ModelBase {
            data,
            use_pack_draw,
            ..
        } = &*self.base;
        let data = data.borrow();
        write!(
            f,
            "名前 {}、フレーム {}、メッシュ {}、共有 {}",
            data.name(),
            data.frames().len(),
            data.meshes().len(),
            Rc::strong_count(&self.base)
        )?;
        if *use_pack_draw {
            f.write_str("、複数同時の描画")?;
        }
        Ok(())
    }

    fn release_device(&self) {
        // どちらも、次に描くときに作り直す。
        self.base.buffers.clear();
        self.shapes.borrow_mut().release_buffers();
    }
}

impl Model {
    fn new(inner: &Inner, base: Rc<ModelBase>) -> Self {
        let data = base.data.borrow();
        let frames = data.frames().iter().map(FrameState::new).collect();
        let meshes = (data.meshes().iter())
            .map(|mesh| MeshDrawMaterial {
                scale: DrawMaterial::with_visible(mesh.visible),
                ..Default::default()
            })
            .collect();
        let shapes = ModelShapes::new(data.shapes().len());
        let materials = MaterialStates::new(data.materials());
        let textures = (data.textures().iter().cloned().zip(&base.textures))
            .map(|(info, image)| TextureState::new(info, image.clone()))
            .collect();
        drop(data);
        Self(Handle::new(
            inner,
            ModelResource {
                base,
                state: Cell::default(),
                frames: RefCell::new(frames),
                meshes: RefCell::new(meshes),
                animation: RefCell::default(),
                shapes: RefCell::new(shapes),
                materials: RefCell::new(materials),
                textures: RefCell::new(textures),
                references: RefCell::default(),
                physics: RefCell::default(),
            },
        ))
    }

    /// 読み込んだモデルのデータを返す。
    #[cfg(feature = "testing")]
    pub(crate) fn data(&self, inner: &Inner) -> Result<ModelData, Error> {
        Ok(self.0.get(inner)?.base.data.borrow().clone())
    }

    /// テクスチャに使う画像を返す。
    #[cfg(feature = "testing")]
    pub(crate) fn graphs(&self, inner: &Inner) -> Result<Vec<Option<Graph>>, Error> {
        let textures = self.0.get(inner)?.textures.borrow();
        Ok(textures
            .iter()
            .map(|texture| texture.graph().cloned())
            .collect())
    }
}

/// [`Dx::create_simple_model`]に渡す頂点です。DxLibの`VERTEX3D`のうち、モデルの作成に使う部分です。
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(alias = "VERTEX3D")]
pub struct ModelVertex {
    /// 座標。
    pub position: Vector,
    /// 法線。長さを1にします。
    pub normal: Vector,
    /// ディフューズカラー。
    pub diffuse: ColorU8,
    /// 画像の座標。左上が(0.0, 0.0)、右下が(1.0, 1.0)です。
    pub uv: (f32, f32),
}

/// 3Dモデルの読み込み、作成、複製、保存の関数です。
///
/// 描画を使わない設定では、モデルを作る関数は[`GraphicsError::Disabled`](crate::GraphicsError::Disabled)を返します。
/// 終了した[`Dx`]や別の[`Dx`]で作った[`Model`]を渡すと、[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// 3Dモデルのファイルを読み込みます。`MV1LoadModel`に当たります。
    ///
    /// 読める形式はMV1、MQO(テキスト形式)、MQOZ、PMD、PMX(バージョン2.0)、VMD、X(テキスト形式と、圧縮していないバイナリ形式)です。
    /// 形式は、拡張子ではなく内容で決めます。
    /// モデルの名前は、ファイルの名前から拡張子を除いたものになります。
    ///
    /// PMDとPMXでは、同じフォルダーから、モデルの名前に3桁の番号を付けたVMDファイルを探し、アニメーションとして読みます。
    /// `player.pmd`なら、`player000.vmd`、`player001.vmd`のように、000番から順に、番号が途切れるまで読みます。
    /// `player000L.vmd`のように、番号の後に`L`があれば、繰り返すアニメーションにします。
    /// 別の名前のVMDファイルは、[`LoadModelOptions::anim_file_path`]で指定します。
    /// VMDファイルを一緒に読むと、PMDとPMXの物理演算の情報で、髪や服の動きを計算して、アニメーションに加えます。
    /// 計算には時間がかかります。[`LoadModelOptions::use_physics_mode`]で、省くか、実行中に計算するようにできます。
    /// 番号の後には、`L`のほかに、物理演算の指定も付けられます。
    ///
    /// - `NP`: 物理演算を使わない
    /// - `G`と番号: [`LoadModelOptions::load_calc_physics_world_gravity`]の、その番号の重力を使う
    /// - `G`と軸の向き: 重力の向きを決める。`GXPYM`なら、X軸の正とY軸の負の向き
    ///
    /// PMXで、どのモデルでも共通のトゥーンの画像を使う材質は、`toon01.bmp`から`toon10.bmp`までの名前の画像を使います。
    /// モデルと同じフォルダーに置いてください。
    ///
    /// VMDだけを読むと、カメラの動きを表すフレームとアニメーションだけを持つモデルになります。
    ///
    /// テクスチャの画像は、モデルのファイルがあるフォルダーを基準に探します。名前が`.bmp`で終わる画像がなければ、
    /// `.bin`に変えた名前も探します。画像のファイルを開けなければ、白い画像を使い、ログに記録します。
    /// アルファの画像が指定されていなければ、[`Dx::load_graph`]と同じように、`_a`を付けた名前のファイルを探します。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// let player = dx.load_model("player.mv1")?;
    /// // 同じデータを共有する、もう1つのモデルを作る。
    /// let player2 = dx.duplicate_model(&player)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - ファイルを読めないとき: [`FileError`]
    /// - 対応する形式でないとき: [`ModelError::UnknownFormat`]
    /// - 内容が壊れているか、対応していない内容があるとき: [`ModelError::Corrupted`]、[`ModelError::Unsupported`]
    /// - PMDやPMXの表情で動く頂点、VMDの動きの長さ、IKと付与の計算、剛体、物理演算の計算のどれかが多すぎるときと、
    ///   Xファイルが同じメッシュなどを多くの所で使うときと、MQOファイルの鏡面や、MQOZファイルを展開した内容が大きすぎるとき:
    ///   [`ModelError::TooLarge`]
    /// - テクスチャの画像のファイルを開いた後で読めないとき: [`FileError`]
    /// - テクスチャの画像の内容が不正なときと、大きすぎるとき: [`Dx::load_graph`]と同じエラー
    /// - BC7の画像を、アルファの画像、反転、高さから法線への変換と組み合わせたとき:
    ///   [`ImageError::UnsupportedFormat`](crate::ImageError::UnsupportedFormat)
    /// - メモリが足りないとき: [`ModelError::OutOfMemory`]など
    #[doc(alias = "MV1LoadModel")]
    #[doc(alias = "MV1LoadModelWithStrLen")]
    pub fn load_model(&self, path: impl AsRef<Path>) -> Result<Model, Error> {
        self.load_model_with_options(path, &LoadModelOptions::default())
    }

    /// 設定を指定して、3Dモデルのファイルを読み込みます。`MV1LoadModel`に当たります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::LoadModelOptions;
    ///
    /// let options = LoadModelOptions {
    ///     re_make_normal: true,
    ///     ..Default::default()
    /// };
    /// let stage = dx.load_model_with_options("stage.mv1", &options)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - `options`の値が範囲の外にあるとき: [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
    /// - ほかは、[`Dx::load_model`]と同じです。
    pub fn load_model_with_options(
        &self,
        path: impl AsRef<Path>,
        options: &LoadModelOptions,
    ) -> Result<Model, Error> {
        let path = path.as_ref();
        self.check_create_model(options)?;
        let support = self.graph_support()?;
        let loader = self.loader();
        let data = load_model_file(&loader, path, options);
        self.write_logs(loader.take_logs());
        let full_path = self.full_path_or_same(path);
        let directory = full_path.parent().unwrap_or(Path::new(""));
        self.create_model(data?, Some(directory), options, &loader, |texture| {
            load_texture_in(
                &loader,
                &support,
                Some(directory),
                texture,
                ImageFiles::default(),
            )
        })
    }

    /// メモリにある3Dモデルのファイルの内容から、モデルを作ります。`MV1LoadModelFromMem`に当たります。
    ///
    /// `read_file`は、テクスチャの画像のファイルの内容を返す関数です。モデルに記録された名前をそのまま渡します。
    /// `None`を返すと、[`Dx::load_model`]でファイルを開けないときと同じように扱います。
    /// アルファの画像を探すために、記録されていない名前でも呼びます。
    ///
    /// PMDとPMXでは、一緒に使うVMDファイルを読むために、`000L.vmd`、なければ`000.vmd`という名前で呼びます。
    /// 内容を返せば、`001L.vmd`のように、次の番号でも呼びます。
    ///
    /// モデルの名前は空になります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::LoadModelOptions;
    ///
    /// let file_image = dx.file_read_fully_load("model/player.mv1")?;
    /// let player = dx.load_model_from_mem(
    ///     &file_image,
    ///     |name| dx.file_read_fully_load(std::path::Path::new("texture").join(name)).ok(),
    ///     &LoadModelOptions::default(),
    /// )?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// ファイルの読み込みを除き、[`Dx::load_model_with_options`]と同じです。
    #[doc(alias = "MV1LoadModelFromMem")]
    pub fn load_model_from_mem(
        &self,
        file_image: &[u8],
        mut read_file: impl FnMut(&Path) -> Option<Vec<u8>>,
        options: &LoadModelOptions,
    ) -> Result<Model, Error> {
        self.check_create_model(options)?;
        let support = self.graph_support()?;
        let loader = self.loader();
        let data = load_model_mem(&loader, file_image, &mut read_file, options);
        self.write_logs(loader.take_logs());
        let mut read_file = |name: &Path| Ok(read_file(name).ok_or_else(|| not_found(name)));
        let mut textures =
            TextureLoader::new(&loader, &support, &mut read_file, ImageFiles::default());
        self.create_model(data?, None, options, &loader, |texture| {
            textures.load(texture)
        })
    }

    /// 同じデータを共有する、別のモデルを作ります。`MV1DuplicateModel`に当たります。
    ///
    /// 頂点やテクスチャなどを`model`と共有するため、読み込み直すより速く、メモリもほとんど使いません。
    /// 位置や再生中のアニメーションなどは、モデルごとに別です。`model`の状態は引き継がず、読み込んだ直後の状態になります。
    /// フレームとメッシュを初めに表示するかは、[`Dx::set_model_frame_base_visible`]と[`Dx::set_model_mesh_base_visible`]の設定に従います。
    ///
    /// # Errors
    ///
    /// 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき、[`Error::HandleOwnerMismatch`]を返します。
    #[doc(alias = "MV1DuplicateModel")]
    pub fn duplicate_model(&self, model: &Model) -> Result<Model, Error> {
        let inner = self.enter();
        let base = Rc::clone(&model.0.get(inner)?.base);
        Ok(Model::new(inner, base))
    }

    /// 頂点やテクスチャも含めて、別のモデルを作ります。`MV1CreateCloneModel`に当たります。
    ///
    /// 共有する部分がないため、頂点や材質などのデータを、`model`に影響を与えずに変えられます。
    /// モデルを並べるだけなら、[`Dx::duplicate_model`]のほうがメモリを使いません。
    /// `model`の位置などの状態は引き継がず、読み込んだ直後の状態になります。
    /// フレームとメッシュを初めに表示するかは、[`Dx::set_model_frame_base_visible`]と[`Dx::set_model_mesh_base_visible`]の設定に従います。
    ///
    /// [`Dx::create_simple_model`]に渡した画像だけは、複製せずに共有します。
    ///
    /// # Errors
    ///
    /// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
    /// - テクスチャを作れないとき: [`Error::Graphics`]
    #[doc(alias = "MV1CreateCloneModel")]
    pub fn create_clone_model(&self, model: &Model) -> Result<Model, Error> {
        let inner = self.enter();
        let base = &model.0.get(inner)?.base;
        let textures = base
            .textures
            .iter()
            .map(|texture| texture.duplicate(self))
            .collect::<Result<_, _>>()?;
        let data = base.data.borrow().clone();
        Ok(Model::new(
            inner,
            ModelBase::new(data, textures, base.directory.clone(), base.use_pack_draw),
        ))
    }

    /// 頂点から、1つのメッシュだけを持つモデルを作ります。`MV1CreateSimpleModel`に当たります。
    ///
    /// `indices`は、`vertices`の番号を、三角形ごとに3つずつ並べたものです。
    /// `graph`を渡すと、ディフューズマップにします。作ったモデルは、`graph`を共有します。
    ///
    /// フレームは「Frame」の1つ、材質は「Material」の1つで、`graph`を渡したときはテクスチャ「Texture」が加わります。
    /// 座標系は左手系で、三角形は、頂点が時計回りに見える側が表です。裏は描きません。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{ColorF, LoadModelOptions, MaterialParam, ModelVertex, Vector, get_color};
    ///
    /// let vertices = [(0.0, 100.0), (100.0, 0.0), (0.0, 0.0)].map(|(x, y)| ModelVertex {
    ///     position: Vector::new(x, y, 0.0),
    ///     normal: Vector::new(0.0, 0.0, -1.0),
    ///     diffuse: get_color(255, 255, 255),
    ///     uv: (x / 100.0, 1.0 - y / 100.0),
    /// });
    /// let material = MaterialParam {
    ///     diffuse: ColorF::new(1.0, 1.0, 1.0, 1.0),
    ///     ambient: ColorF::new(0.2, 0.2, 0.2, 1.0),
    ///     specular: ColorF::new(0.0, 0.0, 0.0, 0.0),
    ///     emissive: ColorF::new(0.0, 0.0, 0.0, 0.0),
    ///     power: 10.0,
    /// };
    /// let options = LoadModelOptions::default();
    /// let triangle = dx.create_simple_model(&vertices, &[0, 1, 2], &material, None, &options)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - `indices`の長さが3の倍数でないときと、`options`の値が範囲の外にあるとき:
    ///   [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
    /// - `indices`に、`vertices`にない番号があるとき: [`ModelError::InvalidSource`]
    /// - 頂点か三角形が多すぎるとき: [`ModelError::TooLarge`]
    /// - 終了した[`Dx`]か別の[`Dx`]で作った`graph`を渡したとき: [`Error::HandleOwnerMismatch`]
    #[doc(alias = "MV1CreateSimpleModel")]
    pub fn create_simple_model(
        &self,
        vertices: &[ModelVertex],
        indices: &[u32],
        material: &MaterialParam,
        graph: Option<&Graph>,
        options: &LoadModelOptions,
    ) -> Result<Model, Error> {
        self.check_create_model(options)?;
        if let Some(graph) = graph {
            self.graph_size(graph)?;
        }
        if !indices.len().is_multiple_of(3) {
            let reason = "3の倍数の個数にしてください";
            return Err(CoreError::invalid_argument("indices", reason).into());
        }
        let data = simple_model(vertices, indices, material, graph.is_some()).build(options)?;
        let textures = graph.cloned().map(ModelTexture::User).into_iter().collect();
        let base = ModelBase::new(data, textures, None, options.use_pack_draw);
        Ok(Model::new(self.enter(), base))
    }

    /// モデルをMV1ファイルに保存します。`MV1SaveModelToMV1File`に当たります。
    ///
    /// 読み込んだ内容に、材質、テクスチャ、頂点のデータ、フレームとメッシュを初めに表示するか、メッシュの描かない面の向きと
    /// 頂点の色を使うかを変えた結果を加えて保存します。
    /// 位置や色の倍率、メッシュの合成の方法、再生中のアニメーションの状態と、[`Dx::set_model_material_draw_add_color`]と
    /// [`ModelMaterialType`]の値の設定は、保存しません。
    /// テクスチャは、画像そのものではなく、画像のファイルの名前を保存します。
    /// [`Dx::set_model_texture_graph`]で設定した画像は、保存しません。
    ///
    /// `anim_model`を渡すと、`model`のアニメーションの代わりに、そのモデルのアニメーションを保存します。
    /// 動かすフレームとシェイプは、名前で対応させます。
    /// [`SaveMv1Options::anim_name_check`]を`false`にすると、フレームは名前ではなく、同じ親を持つフレームの並び順で対応させます。
    ///
    /// 頂点の精度を下げて小さくする設定など、保存の方法は`options`で変えられます。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::SaveMv1Options;
    ///
    /// let player = dx.load_model("player.mv1")?;
    /// let walk = dx.load_model("walk.mv1")?;
    /// let options = SaveMv1Options::default();
    /// dx.save_model_to_mv1_file(&player, "player_walk.mv1", Some(&walk), &options)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// どの場合も、書き込みを始める前なら、ファイルは変わりません。
    ///
    /// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
    /// - `anim_model`のアニメーションが動かすフレームかシェイプが、`model`にないとき: [`ModelError::AnimTargetNotFound`]
    /// - ファイルの大きさが2GiBを超えるときなど、MV1に記録できないとき: [`ModelError::TooLarge`]
    /// - ファイルを書き込めないとき: [`ModelError::Save`]
    #[doc(alias = "MV1SaveModelToMV1File")]
    #[doc(alias = "MV1SaveModelToMV1FileWithStrLen")]
    pub fn save_model_to_mv1_file(
        &self,
        model: &Model,
        path: impl AsRef<Path>,
        anim_model: Option<&Model>,
        options: &SaveMv1Options,
    ) -> Result<(), Error> {
        self.save_model(model, path.as_ref(), anim_model, |data, anim_data| {
            save_mv1(data, anim_data, options)
        })
    }

    /// モデルを、テキスト形式のXファイルに保存します。`MV1SaveModelToXFile`に当たります。
    ///
    /// 読み込んだ内容に、材質、テクスチャ、頂点のデータを変えた結果を加えて保存します。
    /// ただし、Xファイルに記録できる、フレーム、メッシュ、材質の色と1枚目のディフューズマップのファイルの名前、ボーンの重み、
    /// フレームのアニメーションだけを保存します。
    /// シェイプ、物理演算、ライト、頂点カラー、アンビエントカラーなどは、保存しません。
    ///
    /// `anim_model`を渡すと、`model`のアニメーションの代わりに、そのモデルのアニメーションを保存します。
    /// 動かすフレームは、最上位から順に、名前で対応させます。
    /// [`SaveXOptions::anim_name_check`]を`false`にすると、名前ではなく、同じ親を持つフレームの並び順で対応させます。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::SaveXOptions;
    ///
    /// let player = dx.load_model("player.mv1")?;
    /// dx.save_model_to_x_file(&player, "player.x", None, &SaveXOptions::default())?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// どの場合も、書き込みを始める前なら、ファイルは変わりません。
    ///
    /// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
    /// - `anim_model`のアニメーションが動かすフレームが、`model`にないとき: [`ModelError::AnimTargetNotFound`]
    /// - 時刻のほかに有限でない値があるか、Shift_JISで表せないテクスチャのパスがあるとき: [`ModelError::Unsupported`]
    /// - アニメーションか、頂点ごとのボーンの重みが多すぎるときと、ファイルが1GiBを超えるとき: [`ModelError::TooLarge`]
    /// - ファイルを書き込めないとき: [`ModelError::Save`]
    #[doc(alias = "MV1SaveModelToXFile")]
    #[doc(alias = "MV1SaveModelToXFileWithStrLen")]
    pub fn save_model_to_x_file(
        &self,
        model: &Model,
        path: impl AsRef<Path>,
        anim_model: Option<&Model>,
        options: &SaveXOptions,
    ) -> Result<(), Error> {
        self.save_model(model, path.as_ref(), anim_model, |data, anim_data| {
            save_x(data, anim_data, options)
        })
    }

    /// 材質とテクスチャの設定を加えた`model`を、`save`でファイルの内容にして、`path`に書き込む。
    fn save_model(
        &self,
        model: &Model,
        path: &Path,
        anim_model: Option<&Model>,
        save: impl FnOnce(&ModelData, Option<&ModelData>) -> Result<Vec<u8>, ModelError>,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let resource = model.0.get(inner)?;
        let materials = resource.materials.borrow().materials.clone();
        let textures = resource.textures.borrow();
        let textures = textures
            .iter()
            .map(|texture| texture.info.clone())
            .collect();
        let data = (resource.base.data.borrow()).with_materials(materials, textures)?;
        let anim_data = anim_model
            .map(|model| Ok::<_, Error>(model.0.get(inner)?.base.data.borrow()))
            .transpose()?;
        let file_image = save(&data, anim_data.as_deref())?;
        Ok(std::fs::write(path, file_image).map_err(|error| ModelError::save(path, error))?)
    }

    /// モデルを作れる状態で、設定の値が正しいかを確かめる。
    fn check_create_model(&self, options: &LoadModelOptions) -> Result<(), Error> {
        self.enter().graphics.get()?;
        Ok(options.check()?)
    }

    /// `data`のテクスチャの画像を`load_texture`で読み込み、モデルを作る。`directory`は、画像のパスの基準になるフォルダー。
    fn create_model(
        &self,
        data: ModelData,
        directory: Option<&Path>,
        options: &LoadModelOptions,
        loader: &Loader,
        mut load_texture: impl FnMut(&Texture) -> Result<PreparedTexture, Error>,
    ) -> Result<Model, Error> {
        let textures = data
            .textures()
            .iter()
            .map(|texture| {
                if !options.texture_load {
                    return Ok(ModelTexture::None);
                }
                let prepared = load_texture(texture);
                self.write_logs(loader.take_logs());
                prepared?.texture(self)
            })
            .collect::<Result<_, _>>()?;
        let directory = directory.map(Path::to_owned);
        let base = ModelBase::new(data, textures, directory, options.use_pack_draw);
        Ok(Model::new(self.enter(), base))
    }
}

/// [`Dx::create_simple_model`]のモデルの内容。`has_texture`なら、最初のテクスチャをディフューズマップにする。
fn simple_model(
    vertices: &[ModelVertex],
    indices: &[u32],
    param: &MaterialParam,
    has_texture: bool,
) -> SourceModel {
    let mut material = Material {
        name: "Material".to_owned(),
        diffuse: param.diffuse,
        ambient: param.ambient,
        specular: param.specular,
        emissive: param.emissive,
        power: param.power,
        ..Default::default()
    };
    let mut textures = Vec::new();
    if has_texture {
        material.diffuse_layers.push(MaterialLayer {
            texture: Some(0),
            blend_type: LayerBlendType::Translucent,
        });
        textures.push(new_texture("Texture"));
    }
    let corner = |&index: &u32| {
        let index = index as usize;
        SourceCorner {
            position: index,
            normal: index,
            vertex_color: index,
            uvs: vec![index],
        }
    };
    let mesh = SourceMesh {
        positions: vertices
            .iter()
            .map(|vertex| vertex.position.into())
            .collect(),
        normals: vertices.iter().map(|vertex| vertex.normal).collect(),
        vertex_colors: vertices
            .iter()
            .map(|vertex| {
                let ColorU8 { b, g, r, a } = vertex.diffuse;
                let [r, g, b, a] = [r, g, b, a].map(|component| f32::from(component) / 255.0);
                ColorF::new(r, g, b, a)
            })
            .collect(),
        uv_sets: vec![
            vertices
                .iter()
                .map(|vertex| [vertex.uv.0, vertex.uv.1])
                .collect(),
        ],
        faces: indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|face| SourceFace {
                material: 0,
                corners: face.iter().map(corner).collect(),
            })
            .collect(),
        ..Default::default()
    };
    SourceModel {
        frames: vec![SourceFrame {
            name: "Frame".to_owned(),
            meshes: vec![mesh],
            ..Default::default()
        }],
        materials: vec![material],
        textures,
        ..Default::default()
    }
}
