//! 画像ファイルの読み書きです。
//!
//! ファイル全体をメモリに読み込んだデータを、先頭の内容から形式を判定して読みます。

pub mod bmp;
pub mod dds;
mod error;
pub mod jpeg;
pub mod png;
mod raw;
mod reader;
mod tga;
mod tiff;

use std::sync::Arc;

use dxrust_core::{
    BaseImage,
    ColorData,
    ColorU8,
    ImageData,
    ImageError,
    Palette,
    TextureFormat,
    TextureImage,
};
pub use error::ImageFileError;
use reader::Reader;

/// 画像ファイルから読み込んだイメージです。
///
/// 多くの形式では[`BaseImage`]になります。圧縮形式、ミップマップ、キューブマップを含むファイルでは
/// [`TextureImage`]になります。どちらでもよいときは、[`into_base_image`](Self::into_base_image)で変換します。
#[derive(Debug, Clone)]
pub enum GraphImage {
    /// 画素を操作できるイメージ。
    BaseImage(BaseImage),
    /// 圧縮形式、ミップマップ、キューブマップのどれかを使うイメージ。
    TextureImage(TextureImage),
}

impl GraphImage {
    /// 幅を返します。ミップマップがあれば、最も大きい画像の幅です。
    pub fn width(&self) -> u32 {
        match self {
            Self::BaseImage(image) => image.width(),
            Self::TextureImage(image) => image.width(),
        }
    }

    /// 高さを返します。ミップマップがあれば、最も大きい画像の高さです。
    pub fn height(&self) -> u32 {
        match self {
            Self::BaseImage(image) => image.height(),
            Self::TextureImage(image) => image.height(),
        }
    }

    /// 画素を操作できるイメージに変換します。
    ///
    /// [`TextureImage`]からは、最初の面の最も大きい画像を取り出します。圧縮形式は展開します。
    ///
    /// # Errors
    ///
    /// - BC7のとき: [`ImageError::UnsupportedFormat`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    pub fn into_base_image(self) -> Result<BaseImage, ImageError> {
        match self {
            Self::BaseImage(image) => Ok(image),
            Self::TextureImage(image) => image.convert_normal_format(0, 0),
        }
    }
}

impl From<BaseImage> for GraphImage {
    fn from(image: BaseImage) -> Self {
        Self::BaseImage(image)
    }
}

impl From<TextureImage> for GraphImage {
    fn from(image: TextureImage) -> Self {
        Self::TextureImage(image)
    }
}

/// 画像を読み込むときの設定です。
///
/// ```
/// use dxrust_codec::image::LoadImageOptions;
///
/// let options = LoadImageOptions {
///     reverse: true,
///     ..Default::default()
/// };
/// ```
#[doc(alias = "SetUsePremulAlphaConvertLoad")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LoadImageOptions {
    /// `true`なら、左右を反転します。
    pub reverse: bool,
    /// `true`なら、赤、緑、青にアルファを掛けた画像に変換します。
    ///
    /// アルファを持つ画像の形式は[`ColorData::ARGB8`]になります。アルファを持たない画像は変えません。
    pub premul_alpha: bool,
    /// アルファを持たない画像で、完全に透明にする色。アルファは比べません。
    ///
    /// 効果があるのは、[`premul_alpha`](Self::premul_alpha)が`true`で、画像がアルファを持たないときだけです。
    /// 画像の形式は[`ColorData::ARGB8`]になり、この色の画素は全ての成分が0に、ほかの画素は不透明になります。
    pub trans_color: Option<ColorU8>,
    /// 画素の形式。ほかの設定を適用した後に、[`BaseImage::convert_color_data`]で変換します。
    ///
    /// `None`なら、ファイルの内容に合う形式のままにします。
    /// 指定すると、元の形式と同じでも、最初の面の最も大きい画像だけを取り出した[`BaseImage`]になります。
    #[doc(alias = "LoadARGB8ColorSoftImage")]
    #[doc(alias = "LoadARGB8ColorSoftImageToMem")]
    #[doc(alias = "LoadXRGB8ColorSoftImage")]
    #[doc(alias = "LoadXRGB8ColorSoftImageToMem")]
    pub color_data: Option<ColorData>,
}

impl LoadImageOptions {
    /// 設定に従って、読み込んだイメージを変換する。
    fn apply(&self, mut image: GraphImage) -> Result<GraphImage, ImageError> {
        if self.reverse {
            let mut base_image = image.into_base_image()?;
            base_image.reverse_h();
            image = base_image.into();
        }
        if self.premul_alpha {
            let has_alpha = match &image {
                GraphImage::BaseImage(image) => image.color_data().has_alpha(),
                GraphImage::TextureImage(image) => match image.format() {
                    TextureFormat::Normal(color_data) => color_data.has_alpha(),
                    TextureFormat::Compressed(_) => true,
                },
            };
            if has_alpha {
                let mut base_image = image.into_base_image()?;
                base_image.convert_premul_alpha()?;
                image = base_image.into();
            } else if let Some(trans_color) = self.trans_color {
                image = clear_trans_color(image.into_base_image()?, trans_color)?.into();
            }
        }
        if let Some(color_data) = self.color_data {
            let mut base_image = image.into_base_image()?;
            base_image.convert_color_data(color_data)?;
            image = base_image.into();
        }
        Ok(image)
    }
}

/// 不透明な`ARGB8`に変換し、`trans_color`の画素を0にする。
fn clear_trans_color(mut image: BaseImage, trans_color: ColorU8) -> Result<BaseImage, ImageError> {
    image.convert_color_data(ColorData::ARGB8)?;
    let trans_color = ColorU8 {
        a: 255,
        ..trans_color
    };
    for pixel in image.color_rows_mut()?.flatten() {
        if *pixel == trans_color {
            *pixel = ColorU8::default();
        }
    }
    Ok(image)
}

/// 利用者が定義する、画像の読み込み関数です。
///
/// 独自の形式の画像を読むときに実装します。次の形のクロージャも、このトレイトを実装します。
/// 別のスレッドからも呼ばれることがあります。
///
/// ```
/// use std::sync::Arc;
///
/// use dxrust_codec::image::{ImageFileError, UserGraphLoadFunction};
/// use dxrust_core::{BaseImage, ColorData};
///
/// // 先頭の1バイトが幅で、残りがグレースケールの画素の形式。
/// let function: Arc<dyn UserGraphLoadFunction> = Arc::new(|data: &[u8]| {
///     let Some([width, pixels @ ..]) = data.strip_prefix(b"GRAY") else {
///         return Ok(None);
///     };
///     let truncated = ImageFileError::Truncated { format: "GRAY" };
///     let height = pixels.len().checked_div((*width).into()).ok_or(truncated)?;
///     let mut image = BaseImage::from_raw(
///         (*width).into(),
///         height as u32,
///         ColorData::PAL8,
///         (*width).into(),
///         pixels.to_vec(),
///     )?;
///     if let Some(palette) = image.palette_mut() {
///         *palette = dxrust_core::Palette::gray();
///     }
///     Ok(Some(image.into()))
/// });
/// assert!(function.load(b"BM").unwrap().is_none());
/// assert_eq!(function.load(b"GRAY\x02\x00\xff").unwrap().unwrap().width(), 2);
/// ```
pub trait UserGraphLoadFunction: Send + Sync {
    /// 画像を読み込みます。`data`は、ファイル全体の内容です。
    ///
    /// 対応する形式でなければ`Ok(None)`を返します。この場合は、次の読み込み関数か、組み込みの形式で読みます。
    ///
    /// # Errors
    ///
    /// 対応する形式なのに読めないときに、その原因を返します。この場合は、ほかの方法では読みません。
    /// 当てはまるものがなければ[`ImageFileError::UserGraphLoadFunction`]を使います。
    fn load(&self, data: &[u8]) -> Result<Option<GraphImage>, ImageFileError>;
}

impl<F> UserGraphLoadFunction for F
where
    F: Fn(&[u8]) -> Result<Option<GraphImage>, ImageFileError> + Send + Sync,
{
    fn load(&self, data: &[u8]) -> Result<Option<GraphImage>, ImageFileError> {
        self(data)
    }
}

/// 幅と高さ。
type ImageSize = (u32, u32);

/// 組み込みの読み込み処理。
struct Format {
    /// この形式のデータか。先頭の内容だけで判定する。
    matches: fn(&[u8]) -> bool,
    /// 画素を読まずに、大きさを調べる。
    size: fn(&[u8]) -> Result<ImageSize, ImageFileError>,
    load: fn(&[u8]) -> Result<GraphImage, ImageFileError>,
}

/// 判定する順に並べる。TGAは識別用の文字列がないため、最後にする。
const FORMATS: [Format; 8] = [
    Format {
        matches: |data| data.starts_with(b"BM"),
        size: bmp::size,
        load: bmp::load,
    },
    Format {
        matches: |data| data.starts_with(b"DDS "),
        size: dds::size,
        load: dds::load,
    },
    Format {
        matches: |data| data.starts_with(jpeg::SIGNATURE),
        size: jpeg::size,
        load: jpeg::load,
    },
    Format {
        matches: |data| data.starts_with(png::SIGNATURE),
        size: png::size,
        load: png::load,
    },
    Format {
        matches: tiff::matches,
        size: tiff::size,
        load: tiff::load,
    },
    Format {
        matches: |data| data.starts_with(b"BGRA"),
        size: raw::argb_size,
        load: raw::load_argb,
    },
    Format {
        matches: |data| data.starts_with(b"DBIM"),
        size: raw::base_image_size,
        load: raw::load_base_image,
    },
    Format {
        matches: tga::matches,
        size: tga::size,
        load: tga::load,
    },
];

fn find_format(data: &[u8]) -> Result<&'static Format, ImageFileError> {
    const { &FORMATS }
        .iter()
        .find(|format| (format.matches)(data))
        .ok_or(ImageFileError::UnknownFormat)
}

/// `functions`の中で、最初に読めた関数の結果。
fn load_user(
    data: &[u8],
    functions: &[Arc<dyn UserGraphLoadFunction>],
) -> Result<Option<GraphImage>, ImageFileError> {
    functions
        .iter()
        .find_map(|function| function.load(data).transpose())
        .transpose()
}

/// ファイル全体の内容から、イメージを作ります。
///
/// `functions`を順に試し、どれも対応しなければ、組み込みの形式で読みます。
///
/// # Errors
///
/// - 対応する形式でないとき: [`ImageFileError::UnknownFormat`]
/// - 内容が途中で終わるか不正なとき、対応していない機能を使うとき、メモリが足りないとき: その原因
pub fn create_graph_image(
    data: &[u8],
    options: &LoadImageOptions,
    functions: &[Arc<dyn UserGraphLoadFunction>],
) -> Result<GraphImage, ImageFileError> {
    create_graph_image_with(data, options, functions, |_, error| Err(error))
}

/// [`create_graph_image`]と同じ処理をし、組み込みの形式で読めなければ`fallback`で読みます。
///
/// `fallback`は、対応する形式でないときと、組み込みの処理が対応していない機能を使うときに、
/// ファイル全体の内容と、その`Error`を渡して呼びます。壊れたファイルでは呼びません。
///
/// # Errors
///
/// [`create_graph_image`]と同じです。`fallback`を呼んだときは、その`Error`を返します。
pub fn create_graph_image_with<E: From<ImageFileError>>(
    data: &[u8],
    options: &LoadImageOptions,
    functions: &[Arc<dyn UserGraphLoadFunction>],
    fallback: impl FnOnce(&[u8], ImageFileError) -> Result<GraphImage, E>,
) -> Result<GraphImage, E> {
    let image = match load_user(data, functions)? {
        Some(image) => image,
        None => match find_format(data).and_then(|format| (format.load)(data)) {
            Err(error) if uses_fallback(&error) => fallback(data, error)?,
            result => result?,
        },
    };
    Ok(options.apply(image).map_err(ImageFileError::from)?)
}

/// ファイル全体の内容から、画像の幅と高さを調べます。
///
/// 組み込みの形式では、画素のデータを調べません。途中で終わっているファイルでも成功することがあります。
///
/// # Errors
///
/// [`create_graph_image`]と同じです。
pub fn image_size(
    data: &[u8],
    functions: &[Arc<dyn UserGraphLoadFunction>],
) -> Result<(u32, u32), ImageFileError> {
    image_size_with(data, functions, |_, error| Err(error))
}

/// [`image_size`]と同じ処理をし、組み込みの形式で調べられなければ`fallback`で調べます。
///
/// `fallback`を呼ぶ条件は、[`create_graph_image_with`]と同じです。
///
/// # Errors
///
/// [`image_size`]と同じです。`fallback`を呼んだときは、その`Error`を返します。
pub fn image_size_with<E: From<ImageFileError>>(
    data: &[u8],
    functions: &[Arc<dyn UserGraphLoadFunction>],
    fallback: impl FnOnce(&[u8], ImageFileError) -> Result<(u32, u32), E>,
) -> Result<(u32, u32), E> {
    match load_user(data, functions)? {
        Some(image) => Ok((image.width(), image.height())),
        None => match find_format(data).and_then(|format| (format.size)(data)) {
            Err(error) if uses_fallback(&error) => fallback(data, error),
            result => Ok(result?),
        },
    }
}

/// 組み込みの処理が対応していないだけで、ほかの方法なら読めるかもしれないか。
fn uses_fallback(error: &ImageFileError) -> bool {
    matches!(
        error,
        ImageFileError::UnknownFormat | ImageFileError::Unsupported { .. }
    )
}

/// 読み込む画像の画素数の上限。Direct3D 11のテクスチャの最大の大きさ(16384×16384)に当たる。
///
/// 短いデータで巨大なメモリを確保させる、壊れたファイルを防ぐ。
const MAX_PIXELS: u64 = 1 << 28;

/// 読み込む画像の大きさが0でなく、画素数が2の28乗(16384×16384)を超えないことを確かめます。
///
/// # Errors
///
/// 範囲外なら[`ImageError::InvalidSize`]を返します。
pub fn check_size(width: u32, height: u32) -> Result<(), ImageFileError> {
    if (1..=MAX_PIXELS).contains(&(u64::from(width) * u64::from(height))) {
        Ok(())
    } else {
        Err(ImageError::InvalidSize { width, height }.into())
    }
}

/// 必要な分だけのメモリを確保する。
fn reserve(buffer: &mut Vec<u8>, bytes: usize) -> Result<(), ImageError> {
    buffer
        .try_reserve_exact(bytes)
        .map_err(|_| ImageError::OutOfMemory { bytes })
}

/// 余白のない行を並べた、`color_data`の形式の画素に変換する。
fn convert_tight<D: ImageData>(
    image: &BaseImage<D>,
    color_data: ColorData,
) -> Result<Vec<u8>, ImageError> {
    let (width, height) = (image.width(), image.height());
    let size = |width: u32| (width as usize).checked_mul(color_data.pixel_byte());
    let (pitch, len) = size(width)
        .and_then(|pitch| Some((pitch, pitch.checked_mul(height as usize)?)))
        .ok_or(ImageError::InvalidSize { width, height })?;
    let mut data = Vec::new();
    reserve(&mut data, len)?;
    data.resize(len, 0);
    let mut converted = BaseImage::from_raw(width, height, color_data, pitch, data)?;
    image.blt(&mut converted, 0, 0);
    Ok(converted.into_data())
}

/// 行の先頭から`index`番目の成分。`depth`は1、2、4、8、16のどれか。
///
/// 8ビット未満の成分は、上位のビットから順に並ぶ。
fn sample(row: &[u8], depth: u8, index: usize, from_bytes: fn([u8; 2]) -> u16) -> u16 {
    match depth {
        16 => from_bytes([row[index * 2], row[index * 2 + 1]]),
        8 => row[index].into(),
        _ => {
            let per_byte = usize::from(8 / depth);
            let shift = 8 - depth * (index % per_byte + 1) as u8;
            (row[index / per_byte] >> shift & ((1 << depth) - 1)).into()
        }
    }
}

/// `depth`ビットの成分を8ビットにする。狭めるときは上位の8ビットを使い、広げるときは最大の値を255にする。
fn sample_to_u8(value: u16, depth: u8) -> u8 {
    match depth {
        16 => (value >> 8) as u8,
        8 => value as u8,
        _ => (value * 255 / ((1 << depth) - 1)) as u8,
    }
}

/// 先頭から、画素のデータに必要な分を取り出す。
///
/// 行の間に余白がある画像の、最後の行の余白はなくてもよい。
fn pixel_data<'a>(
    reader: &Reader<'a>,
    height: u32,
    pitch: usize,
    row: usize,
) -> Result<&'a [u8], ImageFileError> {
    (height as usize - 1)
        .checked_mul(pitch)
        .and_then(|bytes| bytes.checked_add(row))
        .and_then(|bytes| reader.rest().get(..bytes))
        .ok_or(reader.truncated())
}

/// 画素をそのままの形式で並べたデータの、大きさと形式。大きさは`check_size`で確かめておく。
struct Surfaces {
    width: u32,
    height: u32,
    format: TextureFormat,
    /// `format`がパレットを使う形式のときの色。
    palette: Option<Palette>,
    /// 1行のバイト数。`None`なら余白がない。ミップマップがある画像と圧縮形式では`None`にする。
    pitch: Option<usize>,
    mip_map_count: u32,
    cube_map: bool,
}

impl Surfaces {
    fn read(self, reader: Reader<'_>) -> Result<GraphImage, ImageFileError> {
        match self.format {
            TextureFormat::Normal(color_data) if self.mip_map_count == 1 && !self.cube_map => {
                Ok(self.read_base_image(reader, color_data)?.into())
            }
            _ => Ok(self.read_texture_image(reader)?.into()),
        }
    }

    fn read_base_image(
        self,
        reader: Reader<'_>,
        color_data: ColorData,
    ) -> Result<BaseImage, ImageFileError> {
        let (width, height) = (self.width, self.height);
        let row = (width as usize)
            .checked_mul(color_data.pixel_byte())
            .ok_or(ImageError::InvalidSize { width, height })?;
        let pitch = self.pitch.unwrap_or(row);
        let src = pixel_data(&reader, height, pitch, row)?;
        let mut data = Vec::new();
        reserve(&mut data, src.len())?;
        data.extend(src);
        let mut image = BaseImage::from_raw(width, height, color_data, pitch, data)?;
        if let (Some(dest), Some(palette)) = (image.palette_mut(), self.palette) {
            *dest = palette;
        }
        Ok(image)
    }

    fn read_texture_image(self, mut reader: Reader<'_>) -> Result<TextureImage, ImageFileError> {
        let Self {
            width,
            height,
            format,
            mip_map_count,
            cube_map,
            ..
        } = self;
        let bytes = TextureImage::data_size(format, width, height, mip_map_count, cube_map)?;
        let mut data = Vec::new();
        match self.pitch {
            Some(pitch) => {
                // ミップマップがないので、どの面も同じ大きさになる。行の間の余白を取り除く。
                let surface_num = if cube_map { 6 } else { 1 };
                let row = bytes / surface_num / height as usize;
                let rows = height * surface_num as u32;
                let src = pixel_data(&reader, rows, pitch, row)?;
                reserve(&mut data, bytes)?;
                for line in src.chunks(pitch) {
                    data.extend(&line[..row]);
                }
            }
            None => {
                let src = reader.take(bytes)?;
                reserve(&mut data, bytes)?;
                data.extend(src);
            }
        }
        let image = TextureImage::new(format, width, height, mip_map_count, cube_map, data)?;
        Ok(image)
    }
}
