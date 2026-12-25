//! 画像の作成元。ファイル、メモリ、リソース、画素のデータから、同じ関数で画像を作れるようにする。

use std::{
    fmt,
    path::{Path, PathBuf},
    rc::Rc,
};

use dxrust_codec::image::bmp;
use dxrust_core::{BaseImage, Error as CoreError, ImageData, ImageError, TextureImage};

use super::{graph::image_error, graph_options::GraphOptions};
use crate::{
    BmpInfo,
    DibGraph,
    Dx,
    Error,
    GraphImage,
    LoadImageOptions,
    ResourceId,
    conv_bitmap_to_graph_image,
    loader::Loader,
};

/// [`GraphSource`]が返す、画像の画素と、それに付く情報です。
#[derive(Debug)]
pub struct GraphData {
    /// 画像の画素。
    pub image: GraphImage,
    /// アルファマスク。`Some`なら、赤の成分を画像のアルファにします。`image`と同じ大きさでなければなりません。
    pub alpha_mask: Option<BaseImage>,
    /// 読み込んだファイルのフルパス。[`Dx::graph_file_path`]が返します。
    pub file_path: Option<PathBuf>,
}

impl GraphData {
    pub(super) fn check_alpha_mask(&self) -> Result<(), Error> {
        let size = (self.image.width(), self.image.height());
        match &self.alpha_mask {
            Some(mask) if (mask.width(), mask.height()) != size => {
                let reason = "画像と同じ大きさのアルファマスクが必要です";
                Err(CoreError::invalid_argument("alpha_mask", reason).into())
            }
            _ => Ok(()),
        }
    }
}

impl From<GraphImage> for GraphData {
    /// アルファマスクもファイルのパスもない値を作ります。
    fn from(image: GraphImage) -> Self {
        Self {
            image,
            alpha_mask: None,
            file_path: None,
        }
    }
}

impl From<BaseImage> for GraphData {
    /// アルファマスクもファイルのパスもない値を作ります。
    fn from(image: BaseImage) -> Self {
        GraphImage::from(image).into()
    }
}

impl From<TextureImage> for GraphData {
    /// アルファマスクもファイルのパスもない値を作ります。
    fn from(image: TextureImage) -> Self {
        GraphImage::from(image).into()
    }
}

/// 画像の作成元です。[`Dx::create_graph`]、[`Dx::create_div_graph`]、[`Dx::re_create_graph`]などに渡します。
///
/// DxLibの`LoadGraph`、`CreateGraphFrom…`、`LoadGraphToResource`などの違いに当たります。
/// 次の型が実装しています。
///
/// | 型 | 作成元 |
/// |---|---|
/// | [`str`]、[`String`]、[`Path`]、[`PathBuf`] | 画像ファイルの名前。[`Dx::load_graph`]と同じように読みます。 |
/// | `[u8]`、`[u8; N]`、`Vec<u8>` | メモリにある画像ファイルの内容 |
/// | [`ResourceGraph`] | 実行ファイルに埋め込まれたリソース |
/// | [`BaseImage`] | イメージ(ソフトウェア画像)。一部だけを使うには[`BaseImage::derivation`]を使います。 |
/// | [`TextureImage`]、[`GraphImage`] | ミップマップ、キューブマップ、圧縮形式を含むイメージ |
/// | [`BmpImage`]、[`DibGraph`] | GDIの画像 |
/// | [`AlphaMasked`] | 上のどれかに、アルファマスクを付けたもの |
///
/// 自分の型に実装すると、独自の作成元を加えられます。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{BaseImage, ChannelFormat, ChannelType, GraphOptions, Rect, ResourceGraph};
///
/// let options = GraphOptions::default();
/// let file = dx.create_graph("player.png", &options)?;
/// let resource = dx.create_graph(&ResourceGraph::Bitmap(101.into()), &options)?;
///
/// // 赤、緑、青の順に1バイトずつ並ぶ画素から、2×1の画像を作る。
/// let pixels = [255, 0, 0, 0, 0, 255];
/// let format = ChannelFormat::new(3, ChannelType::U8)?;
/// let image = BaseImage::from_raw(2, 1, format.into(), 6, &pixels[..])?;
/// let graph = dx.create_graph(&image, &options)?;
/// let left = dx.create_graph(&image.derivation(Rect::new(0, 0, 1, 1))?, &options)?;
/// # Ok(())
/// # }
/// ```
pub trait GraphSource {
    /// 画像の画素を用意します。`options`は、画像を作る関数に渡された設定です。
    ///
    /// `options`による画素の変換は、この後に行われます。ここでは、読み込み方を決めるためだけに使います。
    ///
    /// # Errors
    ///
    /// 画素を用意できないときに返すエラーは、型によって異なります。画像を作る関数が、そのまま返します。
    fn graph_data(&self, dx: &Dx, options: &GraphOptions) -> Result<GraphData, Error>;

    /// グラフィックスデバイスが失われた後に、同じ画像をもう一度作るための作成元を返します。
    ///
    /// [`Dx::create_graph`]などが、画素を用意した後に呼びます。返した値は画像が保持し、
    /// [`Dx::reload_file_graph_all`]や、デバイスを作り直したときに、同じ`options`で[`graph_data`](Self::graph_data)を呼びます。
    ///
    /// 既定の実装は`None`を返し、ライブラリが画素の複製を保持します。ファイルから読み直せるときなどは、
    /// 読み直すための値を返すと、メモリの使用量を減らせます。
    ///
    /// 返した値は、画像を破棄するか、内容をすべて置き換えるまで残ります。`Rc<Dx>`や、作る画像そのものを持たせると、
    /// 互いに参照し合うため、どちらも解放されません。
    ///
    /// # Errors
    ///
    /// 値を用意できないとき。そのエラーは、画像を作る関数が返します。
    fn restore_source(
        &self,
        _dx: &Dx,
        _options: &GraphOptions,
    ) -> Result<Option<Rc<dyn GraphSource>>, Error> {
        Ok(None)
    }
}

macro_rules! impl_pointer_source {
    ($($type:ty),*) => {$(
        impl<T: GraphSource + ?Sized> GraphSource for $type {
            fn graph_data(&self, dx: &Dx, options: &GraphOptions) -> Result<GraphData, Error> {
                (**self).graph_data(dx, options)
            }

            fn restore_source(
                &self,
                dx: &Dx,
                options: &GraphOptions,
            ) -> Result<Option<Rc<dyn GraphSource>>, Error> {
                (**self).restore_source(dx, options)
            }
        }
    )*};
}
impl_pointer_source!(&T, Rc<T>);

/// 画像ファイルと、設定によっては、対になるアルファマスクを読む。
pub(super) fn load_graph_file(
    loader: &Loader,
    path: &Path,
    options: &GraphOptions,
) -> Result<(GraphImage, Option<BaseImage>), Error> {
    let load_options = LoadImageOptions::default();
    let image = loader.create_graph_image_to_file(path, &load_options)?;
    // ブレンド画像では、マスクより赤の成分を優先するため、読む必要がない。
    let alpha_mask = if options.alpha_image_load && !options.blend_graph {
        loader.create_alpha_mask(path, &load_options)?
    } else {
        None
    };
    Ok((image, alpha_mask))
}

impl GraphSource for Path {
    fn graph_data(&self, dx: &Dx, options: &GraphOptions) -> Result<GraphData, Error> {
        let (image, alpha_mask) = load_graph_file(&dx.loader(), self, options)?;
        Ok(GraphData {
            image,
            alpha_mask,
            file_path: Some(dx.full_path_or_same(self)),
        })
    }

    /// 後から現在のフォルダーが変わっても同じファイルを読めるように、フルパスを返します。
    fn restore_source(
        &self,
        dx: &Dx,
        _: &GraphOptions,
    ) -> Result<Option<Rc<dyn GraphSource>>, Error> {
        Ok(Some(Rc::new(dx.full_path_or_same(self))))
    }
}

macro_rules! impl_path_source {
    ($($type:ty),*) => {$(
        impl GraphSource for $type {
            fn graph_data(&self, dx: &Dx, options: &GraphOptions) -> Result<GraphData, Error> {
                Path::new(self).graph_data(dx, options)
            }

            fn restore_source(
                &self,
                dx: &Dx,
                options: &GraphOptions,
            ) -> Result<Option<Rc<dyn GraphSource>>, Error> {
                Path::new(self).restore_source(dx, options)
            }
        }
    )*};
}
impl_path_source!(PathBuf, str, String);

/// ファイルの内容を複製する。
pub(super) fn copy_bytes(source: &[u8]) -> Result<Vec<u8>, Error> {
    let mut copy = Vec::new();
    let bytes = source.len();
    copy.try_reserve_exact(bytes)
        .map_err(|_| image_error(ImageError::OutOfMemory { bytes }))?;
    copy.extend_from_slice(source);
    Ok(copy)
}

impl GraphSource for [u8] {
    fn graph_data(&self, dx: &Dx, _: &GraphOptions) -> Result<GraphData, Error> {
        let image = dx.create_graph_image_to_mem(self, &LoadImageOptions::default())?;
        Ok(image.into())
    }

    /// 展開した画素より小さいことが多いため、ファイルの内容の複製を返します。
    fn restore_source(
        &self,
        _: &Dx,
        _: &GraphOptions,
    ) -> Result<Option<Rc<dyn GraphSource>>, Error> {
        Ok(Some(Rc::new(copy_bytes(self)?)))
    }
}

impl<const N: usize> GraphSource for [u8; N] {
    fn graph_data(&self, dx: &Dx, options: &GraphOptions) -> Result<GraphData, Error> {
        self.as_slice().graph_data(dx, options)
    }

    fn restore_source(
        &self,
        dx: &Dx,
        options: &GraphOptions,
    ) -> Result<Option<Rc<dyn GraphSource>>, Error> {
        self.as_slice().restore_source(dx, options)
    }
}

impl GraphSource for Vec<u8> {
    fn graph_data(&self, dx: &Dx, options: &GraphOptions) -> Result<GraphData, Error> {
        self.as_slice().graph_data(dx, options)
    }

    fn restore_source(
        &self,
        dx: &Dx,
        options: &GraphOptions,
    ) -> Result<Option<Rc<dyn GraphSource>>, Error> {
        self.as_slice().restore_source(dx, options)
    }
}

impl<D: ImageData> GraphSource for BaseImage<D> {
    fn graph_data(&self, _: &Dx, _: &GraphOptions) -> Result<GraphData, Error> {
        Ok(copy_base_image(self).map_err(image_error)?.into())
    }
}

impl GraphSource for TextureImage {
    fn graph_data(&self, _: &Dx, _: &GraphOptions) -> Result<GraphData, Error> {
        Ok(copy_texture_image(self).map_err(image_error)?.into())
    }
}

impl GraphSource for GraphImage {
    fn graph_data(&self, dx: &Dx, options: &GraphOptions) -> Result<GraphData, Error> {
        match self {
            Self::BaseImage(image) => image.graph_data(dx, options),
            Self::TextureImage(image) => image.graph_data(dx, options),
        }
    }
}

/// 画素を複製する。`Clone`と違い、メモリが足りなければエラーを返す。
pub(super) fn copy_base_image<D: ImageData>(image: &BaseImage<D>) -> Result<BaseImage, ImageError> {
    let mut copy = BaseImage::new(image.width(), image.height(), image.color_data())?;
    if let (Some(dest), Some(src)) = (copy.palette_mut(), image.palette()) {
        dest.clone_from(src);
    }
    for (dest, src) in copy.rows_mut().zip(image.rows()) {
        dest.copy_from_slice(src);
    }
    Ok(copy)
}

pub(super) fn copy_texture_image(image: &TextureImage) -> Result<TextureImage, ImageError> {
    let mut data = Vec::new();
    let bytes = image.data().len();
    data.try_reserve_exact(bytes)
        .map_err(|_| ImageError::OutOfMemory { bytes })?;
    data.extend_from_slice(image.data());
    TextureImage::new(
        image.format(),
        image.width(),
        image.height(),
        image.mip_map_count(),
        image.graph_data_count() > 1,
        data,
    )
}

pub(super) fn copy_graph_image(image: &GraphImage) -> Result<GraphImage, ImageError> {
    Ok(match image {
        GraphImage::BaseImage(image) => copy_base_image(image)?.into(),
        GraphImage::TextureImage(image) => copy_texture_image(image)?.into(),
    })
}

/// `BITMAPINFO`で表す画素のデータです。[`GraphSource`]として使います。`CreateGraphFromBmp`の引数に当たります。
///
/// 画素のデータの扱いは、[`conv_bitmap_to_graph_image`]と同じです。
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(alias = "CreateGraphFromBmp")]
#[doc(alias = "ReCreateGraphFromBmp")]
#[doc(alias = "CreateDivGraphFromBmp")]
#[doc(alias = "CreateDivGraphFFromBmp")]
#[doc(alias = "ReCreateDivGraphFromBmp")]
#[doc(alias = "ReCreateDivGraphFFromBmp")]
pub struct BmpImage<'a> {
    /// 大きさと形式。
    pub bmp_info: &'a BmpInfo,
    /// 画素のデータ。
    pub graph_data: &'a [u8],
}

impl GraphSource for BmpImage<'_> {
    fn graph_data(&self, _: &Dx, _: &GraphOptions) -> Result<GraphData, Error> {
        Ok(conv_bitmap_to_graph_image(self.bmp_info, self.graph_data)?.into())
    }
}

/// ビットマップの画素を読み込みます。[`DibGraph::base_image`]と同じく、アルファは使いません。
impl GraphSource for DibGraph {
    fn graph_data(&self, _: &Dx, _: &GraphOptions) -> Result<GraphData, Error> {
        Ok(self.base_image()?.into())
    }
}

/// 実行ファイルに埋め込まれた画像のリソースです。[`GraphSource`]として使います。
///
/// リソースは、[`Dx::resource_info`]と同じように探します。
/// 種類が`RT_BITMAP`(2)のリソースには[`Bitmap`](Self::Bitmap)を、ほかの種類には[`File`](Self::File)を使います。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{GraphOptions, ResourceGraph};
///
/// let source = ResourceGraph::File {
///     name: "PLAYER".into(),
///     kind: "PNG".into(),
/// };
/// let player = dx.create_graph(&source, &GraphOptions::default())?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[doc(alias = "LoadGraphToResource")]
#[doc(alias = "LoadGraphToResourceWithStrLen")]
#[doc(alias = "LoadGraphToResource2")]
#[doc(alias = "LoadGraphToResourceWithStrLen2")]
#[doc(alias = "LoadDivGraphToResource")]
#[doc(alias = "LoadDivGraphToResourceWithStrLen")]
#[doc(alias = "LoadDivGraphToResource2")]
#[doc(alias = "LoadDivGraphToResourceWithStrLen2")]
#[doc(alias = "LoadDivGraphFToResource")]
#[doc(alias = "LoadDivGraphFToResourceWithStrLen")]
#[doc(alias = "LoadDivGraphFToResource2")]
#[doc(alias = "LoadDivGraphFToResourceWithStrLen2")]
pub enum ResourceGraph<'a> {
    /// ビットマップ(`RT_BITMAP`)のリソース。
    Bitmap(ResourceId<'a>),
    /// 画像ファイルをそのまま埋め込んだリソース。
    File {
        /// リソースの名前。
        name: ResourceId<'a>,
        /// リソースの種類。
        kind: ResourceId<'a>,
    },
}

/// `RT_BITMAP`の値。
pub(super) const RT_BITMAP: ResourceId<'_> = ResourceId::Id(2);

impl GraphSource for ResourceGraph<'_> {
    fn graph_data(&self, dx: &Dx, options: &GraphOptions) -> Result<GraphData, Error> {
        match *self {
            Self::Bitmap(name) => Ok(bmp::load_dib(dx.resource_info(name, RT_BITMAP)?)?.into()),
            Self::File { name, kind } => dx.resource_info(name, kind)?.graph_data(dx, options),
        }
    }

    fn restore_source(
        &self,
        dx: &Dx,
        options: &GraphOptions,
    ) -> Result<Option<Rc<dyn GraphSource>>, Error> {
        match *self {
            Self::Bitmap(_) => Ok(None),
            Self::File { name, kind } => dx.resource_info(name, kind)?.restore_source(dx, options),
        }
    }
}

/// アルファマスクを付けた作成元です。[`GraphSource`]として使います。
///
/// `alpha_mask`の赤の成分を、`image`のアルファにします。2つは同じ大きさでなければなりません。
/// `image`が画像ファイルの名前でも、名前に`_a`を付けたファイルは探しません。
/// [`GraphOptions::blend_graph`]が`true`なら、`alpha_mask`は読み込みません。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{AlphaMasked, GraphOptions};
///
/// let source = AlphaMasked {
///     image: "player.jpg",
///     alpha_mask: "player_mask.png",
/// };
/// let player = dx.create_graph(&source, &GraphOptions::default())?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Copy)]
#[doc(alias = "CreateGraphFromGraphImage2")]
#[doc(alias = "ReCreateGraphFromGraphImage2")]
#[doc(alias = "CreateDivGraphFromGraphImage2")]
#[doc(alias = "CreateDivGraphFFromGraphImage2")]
#[doc(alias = "ReCreateDivGraphFromGraphImage2")]
#[doc(alias = "ReCreateDivGraphFFromGraphImage2")]
pub struct AlphaMasked<I, M> {
    /// 画像。
    pub image: I,
    /// アルファマスク。圧縮形式は展開し、ミップマップとキューブマップからは、最初の面の最も大きい画像を使います。
    pub alpha_mask: M,
}

impl<I, M> fmt::Debug for AlphaMasked<I, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AlphaMasked").finish_non_exhaustive()
    }
}

impl<I: GraphSource, M: GraphSource> GraphSource for AlphaMasked<I, M> {
    fn graph_data(&self, dx: &Dx, options: &GraphOptions) -> Result<GraphData, Error> {
        let options = GraphOptions {
            alpha_image_load: false,
            ..options.clone()
        };
        let mut data = self.image.graph_data(dx, &options)?;
        data.alpha_mask = if options.blend_graph {
            None
        } else {
            let mask = self.alpha_mask.graph_data(dx, &options)?;
            Some(mask.image.into_base_image().map_err(image_error)?)
        };
        Ok(data)
    }

    /// どちらかの作成元が`None`を返すなら、`None`を返します。
    fn restore_source(
        &self,
        dx: &Dx,
        options: &GraphOptions,
    ) -> Result<Option<Rc<dyn GraphSource>>, Error> {
        let Some(image) = self.image.restore_source(dx, options)? else {
            return Ok(None);
        };
        if options.blend_graph {
            // `graph_data`と同じく、アルファマスクは使わない。
            let alpha_mask = Rc::clone(&image);
            return Ok(Some(Rc::new(AlphaMasked { image, alpha_mask })));
        }
        let Some(alpha_mask) = self.alpha_mask.restore_source(dx, options)? else {
            return Ok(None);
        };
        Ok(Some(Rc::new(AlphaMasked { image, alpha_mask })))
    }
}
