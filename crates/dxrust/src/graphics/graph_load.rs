//! 画像とマスクの非同期読み込み。
//!
//! 復号と、テクスチャに送る形式への変換までを、作業スレッドで行う。

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use dxrust_codec::image::bmp;
use dxrust_core::{BaseImage, ImageData, TextureImage};

use super::{
    contents::{KeptData, copy_data},
    graph::{Graph, GraphSupport, GraphTexture, image_error},
    graph_create::{check_same_size, surfaces_for},
    graph_div::{GraphDivision, check_create_div, divided_graphs},
    graph_options::GraphOptions,
    graph_source::{
        AlphaMasked,
        BmpImage,
        GraphData,
        GraphSource,
        RT_BITMAP,
        ResourceGraph,
        copy_base_image,
        copy_bytes,
        copy_graph_image,
        copy_texture_image,
        load_graph_file,
    },
    mask::{Mask, divided_masks, mask_options, whole_mask},
    render_target::screen_options,
    surfaces::Surfaces,
};
use crate::{
    AsyncLoad,
    AsyncLoadTask,
    DibGraph,
    Dx,
    Error,
    GraphImage,
    LoadImageOptions,
    async_load::OrderKey,
    conv_bitmap_to_graph_image,
    loader::Loader,
};

mod sealed {
    use super::LoadSource;
    use crate::{Dx, Error, GraphOptions};

    pub trait IntoLoadSource {
        fn into_load_source(self, dx: &Dx, options: &GraphOptions) -> Result<LoadSource, Error>;
    }
}
use sealed::IntoLoadSource;

/// 別のスレッドで画像を読み込むときの作成元です。[`AsyncLoad::create_graph`]などに渡します。
///
/// [`GraphSource`]を実装する型のうち、次のものの、値か参照が実装しています。
///
/// - 画像ファイルの名前([`str`]、[`String`]、[`Path`]、[`PathBuf`])
/// - メモリにある画像ファイルの内容(`[u8]`、`[u8; N]`、`Vec<u8>`)
/// - [`ResourceGraph`]
/// - [`BaseImage`]、[`TextureImage`]、[`GraphImage`]、[`BmpImage`]、[`DibGraph`]
/// - [`AlphaMasked`]
///
/// 参照を渡すと、読み込みを始めるときに、内容を複製します。複製を避けるには、値を渡します。
///
/// 自分の型には実装できません。独自の作成元は、別のスレッドで[`GraphImage`]などを作ってから渡してください。
/// 独自の形式のファイルを読むには、[`Dx::add_user_graph_load_function`]を使います。
pub trait AsyncGraphSource: IntoLoadSource {}

impl<T: IntoLoadSource> AsyncGraphSource for T {}

/// 作業スレッドに渡す作成元。読み込んだ後は、画像の内容を戻すために持ち続ける。
pub enum LoadSource {
    File {
        path: PathBuf,
        /// 画像に記録するフルパス。
        full_path: PathBuf,
    },
    /// 画像ファイルの内容。
    Memory(Vec<u8>),
    /// ビットマップのリソースの内容。
    Bitmap(Vec<u8>),
    Image(GraphImage),
    AlphaMasked {
        image: Box<Self>,
        alpha_mask: Option<Box<Self>>,
    },
}

impl LoadSource {
    fn load(&self, loader: &Loader, options: &GraphOptions) -> Result<GraphData, Error> {
        Ok(match self {
            Self::File { path, full_path } => {
                let (image, alpha_mask) = load_graph_file(loader, path, options)?;
                GraphData {
                    image,
                    alpha_mask,
                    file_path: Some(full_path.clone()),
                }
            }
            Self::Memory(file_image) => loader
                .create_graph_image_to_mem(file_image, &LoadImageOptions::default())?
                .into(),
            Self::Bitmap(data) => bmp::load_dib(data)?.into(),
            Self::Image(image) => copy_graph_image(image).map_err(image_error)?.into(),
            Self::AlphaMasked { image, alpha_mask } => {
                let options = GraphOptions {
                    alpha_image_load: false,
                    ..options.clone()
                };
                let mut data = image.load(loader, &options)?;
                data.alpha_mask = match alpha_mask {
                    Some(mask) => {
                        let mask = mask.load(loader, &options)?;
                        Some(mask.image.into_base_image().map_err(image_error)?)
                    }
                    None => None,
                };
                data
            }
        })
    }
}

impl LoadSource {
    /// 読み込んだものと、内容を戻すために持ち続けるものを返す。
    ///
    /// `Dx::create_graph`と同じく、ファイルとメモリの画像を組み合わせたものは、読み込んだ画素を持ち続ける。
    fn load_and_keep(
        self,
        loader: &Loader,
        options: &GraphOptions,
    ) -> Result<(GraphData, Self), Error> {
        let data = self.load(loader, options)?;
        let is_file = |source: &Self| matches!(source, Self::File { .. });
        let is_image = |source: &Self| matches!(source, Self::Image(_) | Self::Bitmap(_));
        let kept = if self.any(is_file) && self.any(is_image) {
            let GraphData {
                image, alpha_mask, ..
            } = copy_data(&data).map_err(image_error)?;
            Self::AlphaMasked {
                image: Box::new(Self::Image(image)),
                alpha_mask: alpha_mask.map(|mask| Box::new(Self::Image(mask.into()))),
            }
        } else {
            self.into_kept()
        };
        Ok((data, kept))
    }

    /// 組み合わせた作成元のどれかが、`predicate`を満たすか。
    fn any(&self, predicate: fn(&Self) -> bool) -> bool {
        match self {
            Self::AlphaMasked { image, alpha_mask } => {
                image.any(predicate) || alpha_mask.as_ref().is_some_and(|mask| mask.any(predicate))
            }
            source => predicate(source),
        }
    }

    /// 読み込んだ後に、内容を戻すために持ち続ける形にする。
    ///
    /// 後でカレントディレクトリが変わっても同じファイルを読むように、読み込み方法によらず、フルパスで開く。
    fn into_kept(self) -> Self {
        match self {
            Self::File { full_path, .. } => Self::File {
                path: full_path.clone(),
                full_path,
            },
            Self::AlphaMasked { image, alpha_mask } => Self::AlphaMasked {
                image: Box::new(image.into_kept()),
                alpha_mask: alpha_mask.map(|mask| Box::new(mask.into_kept())),
            },
            source => source,
        }
    }
}

impl GraphSource for LoadSource {
    fn graph_data(&self, dx: &Dx, options: &GraphOptions) -> Result<GraphData, Error> {
        self.load(&dx.loader(), options)
    }
}

macro_rules! impl_path_source {
    ($($type:ty),*) => {$(
        impl IntoLoadSource for $type {
            fn into_load_source(self, dx: &Dx, _: &GraphOptions) -> Result<LoadSource, Error> {
                let path: &Path = self.as_ref();
                Ok(LoadSource::File {
                    path: dx.async_load_path(path),
                    full_path: dx.full_path_or_same(path),
                })
            }
        }
    )*};
}
impl_path_source!(&str, String, &String, &Path, PathBuf, &PathBuf);

impl IntoLoadSource for Vec<u8> {
    fn into_load_source(self, _: &Dx, _: &GraphOptions) -> Result<LoadSource, Error> {
        Ok(LoadSource::Memory(self))
    }
}

macro_rules! impl_memory_source {
    ($([$($n:ident)?] $type:ty),*) => {$(
        impl$(<const $n: usize>)? IntoLoadSource for $type {
            fn into_load_source(self, _: &Dx, _: &GraphOptions) -> Result<LoadSource, Error> {
                Ok(LoadSource::Memory(copy_bytes(self.as_ref())?))
            }
        }
    )*};
}
impl_memory_source!([] &[u8], [] &Vec<u8>, [N] [u8; N], [N] &[u8; N]);

macro_rules! impl_image_source {
    ($($type:ty),*) => {$(
        impl IntoLoadSource for $type {
            fn into_load_source(self, _: &Dx, _: &GraphOptions) -> Result<LoadSource, Error> {
                Ok(LoadSource::Image(self.into()))
            }
        }
    )*};
}
impl_image_source!(BaseImage, TextureImage, GraphImage);

impl<D: ImageData> IntoLoadSource for &BaseImage<D> {
    fn into_load_source(self, _: &Dx, _: &GraphOptions) -> Result<LoadSource, Error> {
        let copy = copy_base_image(self).map_err(image_error)?;
        Ok(LoadSource::Image(copy.into()))
    }
}

impl IntoLoadSource for &TextureImage {
    fn into_load_source(self, _: &Dx, _: &GraphOptions) -> Result<LoadSource, Error> {
        let copy = copy_texture_image(self).map_err(image_error)?;
        Ok(LoadSource::Image(copy.into()))
    }
}

impl IntoLoadSource for &GraphImage {
    fn into_load_source(self, _: &Dx, _: &GraphOptions) -> Result<LoadSource, Error> {
        Ok(LoadSource::Image(
            copy_graph_image(self).map_err(image_error)?,
        ))
    }
}

impl IntoLoadSource for BmpImage<'_> {
    fn into_load_source(self, _: &Dx, _: &GraphOptions) -> Result<LoadSource, Error> {
        let image = conv_bitmap_to_graph_image(self.bmp_info, self.graph_data)?;
        Ok(LoadSource::Image(image.into()))
    }
}

impl IntoLoadSource for DibGraph {
    fn into_load_source(self, dx: &Dx, options: &GraphOptions) -> Result<LoadSource, Error> {
        (&self).into_load_source(dx, options)
    }
}

impl IntoLoadSource for &DibGraph {
    fn into_load_source(self, _: &Dx, _: &GraphOptions) -> Result<LoadSource, Error> {
        Ok(LoadSource::Image(self.base_image()?.into()))
    }
}

impl IntoLoadSource for ResourceGraph<'_> {
    fn into_load_source(self, dx: &Dx, _: &GraphOptions) -> Result<LoadSource, Error> {
        Ok(match self {
            Self::Bitmap(name) => {
                LoadSource::Bitmap(copy_bytes(dx.resource_info(name, RT_BITMAP)?)?)
            }
            Self::File { name, kind } => {
                LoadSource::Memory(copy_bytes(dx.resource_info(name, kind)?)?)
            }
        })
    }
}

macro_rules! impl_copied_source {
    ($($type:ty),*) => {$(
        impl IntoLoadSource for &$type {
            fn into_load_source(self, dx: &Dx, options: &GraphOptions) -> Result<LoadSource, Error> {
                (*self).into_load_source(dx, options)
            }
        }
    )*};
}
impl_copied_source!(BmpImage<'_>, ResourceGraph<'_>);

impl<I: IntoLoadSource, M: IntoLoadSource> IntoLoadSource for AlphaMasked<I, M> {
    fn into_load_source(self, dx: &Dx, options: &GraphOptions) -> Result<LoadSource, Error> {
        Ok(LoadSource::AlphaMasked {
            image: Box::new(self.image.into_load_source(dx, options)?),
            // ブレンド画像には使わないので、誤りがあっても失敗しないように、用意もしない。
            alpha_mask: if options.blend_graph {
                None
            } else {
                Some(Box::new(self.alpha_mask.into_load_source(dx, options)?))
            },
        })
    }
}

/// 作業スレッドで用意した、テクスチャの作成に使う値。
pub(crate) struct PreparedGraph {
    surfaces: Surfaces,
    options: GraphOptions,
    /// 内容を戻すための作成元。`None`なら、すべての成分が0の画像にする。
    kept: Option<LoadSource>,
    file_path: Option<PathBuf>,
}

impl PreparedGraph {
    fn load(
        loader: &Loader,
        support: &GraphSupport,
        source: LoadSource,
        options: GraphOptions,
    ) -> Result<Self, Error> {
        let (mut data, kept) = source.load_and_keep(loader, &options)?;
        let file_path = data.file_path.take();
        Ok(Self {
            surfaces: support.surfaces(data, &options)?,
            options,
            kept: Some(kept),
            file_path,
        })
    }

    fn texture(self, dx: &Dx) -> Result<(GraphTexture, Option<Rc<Path>>), Error> {
        let graphics = dx.enter().graphics.get()?;
        let texture = GraphTexture::new(&graphics, &self.surfaces, &self.options)?;
        if let Some(kept) = self.kept {
            texture.set_source(Rc::new(kept), &self.options);
        }
        Ok((texture, self.file_path.map(Rc::from)))
    }

    fn graph(self, dx: &Dx) -> Result<Graph, Error> {
        let (texture, file_path) = self.texture(dx)?;
        Ok(Graph::from_texture(dx.enter(), texture, file_path))
    }
}

/// 作業スレッドで用意した、3Dモデルに貼る画像の作成に使う値。
pub(crate) struct PreparedModelGraph {
    surfaces: Surfaces,
    options: GraphOptions,
    kept: KeptData,
    /// 小さいミップマップを作るか。
    generates_mip_maps: bool,
}

impl PreparedModelGraph {
    /// 圧縮していない画像にミップマップがなければ、最も小さいものまで作る。
    ///
    /// ミップマップを使えない形式と、機能レベル10.0未満で大きさが2の累乗でないときは、作らない。
    pub(crate) fn new(
        support: &GraphSupport,
        data: GraphData,
        options: GraphOptions,
    ) -> Result<Self, Error> {
        let kept = KeptData::copy(&data)?;
        let mut surfaces = support.surfaces(data, &options)?;
        let generates_mip_maps = support.add_mip_maps(&mut surfaces, &options)?;
        Ok(Self {
            surfaces,
            options,
            kept,
            generates_mip_maps,
        })
    }

    pub(crate) fn graph(self, dx: &Dx) -> Result<Graph, Error> {
        let inner = dx.enter();
        let graphics = inner.graphics.get()?;
        let texture = GraphTexture::new(&graphics, &self.surfaces, &self.options)?;
        if self.generates_mip_maps {
            texture.finish(&graphics)?;
        }
        texture.set_source(Rc::new(self.kept), &self.options);
        texture.set_library();
        Ok(Graph::from_texture(inner, texture, None))
    }
}

fn load_mask_image(loader: &Loader, source: &LoadSource) -> Result<BaseImage, Error> {
    let data = source.load(loader, &mask_options())?;
    data.image.into_base_image().map_err(image_error)
}

impl Dx {
    pub(crate) fn graph_support(&self) -> Result<GraphSupport, Error> {
        Ok(self.enter().graphics.get()?.device.graph_support.clone())
    }
}

/// 画像の読み込みと作成です。
///
/// 内容を置き換える関数([`re_create_graph`](Self::re_create_graph)と[`re_create_div_graph`](Self::re_create_div_graph))で、
/// 同じ画像を何度か指定すると、始めた順に置き換えます。
impl AsyncLoad<'_> {
    /// [`Dx::load_graph`]の、別のスレッドで行う版です。
    pub fn load_graph(&self, path: impl AsRef<Path>) -> AsyncLoadTask<Graph> {
        self.load_graph_with_options(path, &GraphOptions::default())
    }

    /// [`Dx::load_graph_with_options`]の、別のスレッドで行う版です。
    pub fn load_graph_with_options(
        &self,
        path: impl AsRef<Path>,
        options: &GraphOptions,
    ) -> AsyncLoadTask<Graph> {
        self.create_graph(path.as_ref(), options)
    }

    /// [`Dx::create_graph`]の、別のスレッドで行う版です。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{AlphaMasked, GraphOptions};
    ///
    /// let source = AlphaMasked {
    ///     image: "player.jpg",
    ///     alpha_mask: "player_mask.png",
    /// };
    /// let player = dx.async_load().create_graph(source, &GraphOptions::default());
    /// // ほかの準備をする。
    /// let player = dx.wait_handle_async_load(player)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn create_graph(
        &self,
        source: impl AsyncGraphSource,
        options: &GraphOptions,
    ) -> AsyncLoadTask<Graph> {
        let prepared = (self.dx)
            .graph_support()
            .and_then(|support| Ok((support, source.into_load_source(self.dx, options)?)));
        let options = options.clone();
        self.start(
            prepared,
            |loader, (support, source)| PreparedGraph::load(loader, &support, source, options),
            |dx, prepared| prepared.graph(dx),
        )
    }

    /// [`Dx::load_div_graph`]の、別のスレッドで行う版です。
    pub fn load_div_graph(
        &self,
        path: impl AsRef<Path>,
        division: &GraphDivision,
    ) -> AsyncLoadTask<Vec<Graph>> {
        self.create_div_graph(path.as_ref(), division, &GraphOptions::default())
    }

    /// [`Dx::create_div_graph`]の、別のスレッドで行う版です。
    pub fn create_div_graph(
        &self,
        source: impl AsyncGraphSource,
        division: &GraphDivision,
        options: &GraphOptions,
    ) -> AsyncLoadTask<Vec<Graph>> {
        let prepared = self.dx.graph_support().and_then(|support| {
            check_create_div(division, options)?;
            Ok((support, source.into_load_source(self.dx, options)?))
        });
        let (division, options) = (*division, options.clone());
        self.start(
            prepared,
            move |loader, (support, source)| {
                let reverse = options.reverse;
                let prepared = PreparedGraph::load(loader, &support, source, options)?;
                let Surfaces { width, height, .. } = prepared.surfaces;
                let areas = division
                    .areas(width, height, reverse)
                    .map_err(image_error)?;
                Ok((prepared, areas))
            },
            |dx, (prepared, areas)| {
                let (texture, file_path) = prepared.texture(dx)?;
                divided_graphs(dx.enter(), texture, areas, file_path.as_ref())
            },
        )
    }

    /// [`Dx::re_create_graph`]の、別のスレッドで行う版です。
    ///
    /// 画像の内容は、読み込みが終わるときに変わります。それまでは、前の内容で描けます。
    /// その間に[`Dx::re_create_graph`]などで変えた内容は、読み込みが終わるときに置き換わります。
    pub fn re_create_graph(
        &self,
        graph: &Graph,
        source: impl AsyncGraphSource,
        options: &GraphOptions,
    ) -> AsyncLoadTask<()> {
        let prepare = || {
            let inner = self.dx.enter();
            let resource = graph.get(inner)?;
            inner.graphics.get()?;
            let texture = &resource.texture;
            let target = RecreateTarget {
                format: texture.format,
                cube_map: texture.cube_map,
                size: resource.size(),
                is_whole: resource.uses_whole_texture(),
            };
            let source = source.into_load_source(self.dx, options)?;
            Ok(((target, source), order_key(texture)))
        };
        let (prepared, order) = split_order(prepare(), |key| vec![key]);
        let graph = graph.clone();
        let options = options.clone();
        let work_options = options.clone();
        self.start_in_order(
            prepared,
            order,
            move |loader, (target, source)| {
                let (mut data, kept) = source.load_and_keep(loader, &work_options)?;
                data.check_alpha_mask()?;
                check_same_size(&data, target.size)?;
                let file_path = data.file_path.take();
                let surfaces = surfaces_for(target.format, target.cube_map, data, &work_options)?;
                Ok((surfaces, target.is_whole.then_some(kept), file_path))
            },
            move |dx, (surfaces, kept, file_path)| {
                let kept = kept.map(|kept| Rc::new(kept) as Rc<dyn GraphSource>);
                dx.transfer_surfaces(&graph, &surfaces, (0, 0), kept, &options)?;
                let resource = graph.get(dx.enter())?;
                resource.file_path.replace(file_path.map(Rc::from));
                Ok(())
            },
        )
    }

    /// [`Dx::re_create_div_graph`]の、別のスレッドで行う版です。
    ///
    /// 画像の内容は、読み込みが終わるときに変わります。それまでは、前の内容で描けます。
    pub fn re_create_div_graph(
        &self,
        graphs: &[Graph],
        source: impl AsyncGraphSource,
        division: &GraphDivision,
        options: &GraphOptions,
    ) -> AsyncLoadTask<()> {
        let prepare = || {
            let inner = self.dx.enter();
            inner.graphics.get()?;
            let target = self.dx.div_target(graphs, division)?;
            let mut order = graphs
                .iter()
                .map(|graph| Ok(order_key(&graph.get(inner)?.texture)))
                .collect::<Result<Vec<_>, Error>>()?;
            order.sort_unstable();
            order.dedup();
            let source = source.into_load_source(self.dx, options)?;
            Ok(((target, source), order))
        };
        let (prepared, order) = split_order(prepare(), |order| order);
        let graphs = graphs.to_vec();
        let division = *division;
        let options = options.clone();
        let work_options = options.clone();
        self.start_in_order(
            prepared,
            order,
            move |loader, (target, source)| {
                let (mut data, kept) = source.load_and_keep(loader, &work_options)?;
                data.check_alpha_mask()?;
                let sheet = target.sheet(&division, &data, &work_options)?;
                let file_path = data.file_path.take();
                let surfaces = target.surfaces(&sheet, data, &work_options)?;
                Ok((surfaces, sheet, kept, file_path))
            },
            move |dx, (surfaces, sheet, kept, file_path)| {
                let kept = (sheet.is_whole).then(|| Rc::new(kept) as Rc<dyn GraphSource>);
                let file_path = file_path.map(Rc::from);
                dx.write_div_graphs(&graphs, &sheet.areas, &surfaces, kept, file_path, &options)
            },
        )
    }

    /// [`Dx::make_graph`]の、別のスレッドで行う版です。
    pub fn make_graph(&self, width: u32, height: u32) -> AsyncLoadTask<Graph> {
        self.make_graph_with_options(width, height, &GraphOptions::default())
    }

    /// [`Dx::make_graph_with_options`]の、別のスレッドで行う版です。
    pub fn make_graph_with_options(
        &self,
        width: u32,
        height: u32,
        options: &GraphOptions,
    ) -> AsyncLoadTask<Graph> {
        let options = options.clone();
        self.start(
            self.dx.graph_support(),
            move |_, support| {
                Ok(PreparedGraph {
                    surfaces: support.empty_surfaces(width, height, &options)?,
                    options,
                    kept: None,
                    file_path: None,
                })
            },
            |dx, prepared| prepared.graph(dx),
        )
    }

    /// [`Dx::make_screen`]の、別のスレッドで行う版です。
    pub fn make_screen(&self, width: u32, height: u32, use_alpha: bool) -> AsyncLoadTask<Graph> {
        self.make_graph_with_options(width, height, &screen_options(use_alpha))
    }
}

/// 内容を置き換える画像の情報。
struct RecreateTarget {
    format: dxrust_core::TextureFormat,
    cube_map: bool,
    size: (u32, u32),
    /// 画像がテクスチャの全体を使うか。
    is_whole: bool,
}

fn order_key(texture: &Rc<GraphTexture>) -> OrderKey {
    Rc::as_ptr(texture).cast()
}

/// 作業スレッドに送る値と、組み立てる順を決める値を分ける。
fn split_order<P, K>(
    prepared: Result<(P, K), Error>,
    keys: impl FnOnce(K) -> Vec<OrderKey>,
) -> (Result<P, Error>, Vec<OrderKey>) {
    match prepared {
        Ok((prepared, order)) => (Ok(prepared), keys(order)),
        Err(error) => (Err(error), Vec::new()),
    }
}

/// マスクの読み込みと作成です。
impl AsyncLoad<'_> {
    /// [`Dx::load_mask`]の、別のスレッドで行う版です。
    pub fn load_mask(&self, path: impl AsRef<Path>) -> AsyncLoadTask<Mask> {
        self.create_mask(path.as_ref())
    }

    /// [`Dx::create_mask`]の、別のスレッドで行う版です。
    pub fn create_mask(&self, source: impl AsyncGraphSource) -> AsyncLoadTask<Mask> {
        self.start(
            source.into_load_source(self.dx, &mask_options()),
            |loader, source| whole_mask(&load_mask_image(loader, &source)?),
            |_, mask| Ok(mask),
        )
    }

    /// [`Dx::load_div_mask`]の、別のスレッドで行う版です。
    pub fn load_div_mask(
        &self,
        path: impl AsRef<Path>,
        division: &GraphDivision,
    ) -> AsyncLoadTask<Vec<Mask>> {
        self.create_div_mask(path.as_ref(), division)
    }

    /// [`Dx::create_div_mask`]の、別のスレッドで行う版です。
    pub fn create_div_mask(
        &self,
        source: impl AsyncGraphSource,
        division: &GraphDivision,
    ) -> AsyncLoadTask<Vec<Mask>> {
        let prepared = division
            .check()
            .map_err(Error::from)
            .and_then(|()| source.into_load_source(self.dx, &mask_options()));
        let division = *division;
        self.start(
            prepared,
            move |loader, source| divided_masks(&load_mask_image(loader, &source)?, &division),
            |_, masks| Ok(masks),
        )
    }
}
