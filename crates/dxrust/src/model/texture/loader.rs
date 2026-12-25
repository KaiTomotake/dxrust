//! モデルのテクスチャの読み込み。

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

use dxrust_core::{
    BaseImage,
    ColorData,
    ColorF,
    ColorU8,
    CompressedFormat,
    Error as CoreError,
    FileError,
    ImageError,
    PixelAlpha,
    TextureFormat,
};
use dxrust_model::Texture;

use super::ModelTexture;
use crate::{
    Dx,
    Error,
    GraphData,
    GraphImage,
    GraphOptions,
    LoadImageOptions,
    TransColor,
    graphics::{GraphSupport, PreparedModelGraph},
    loader::Loader,
};

/// 高さから法線を求めるときの、隣の画素との距離の下限。原典と同じ値。
const MIN_NEXT_PIXEL_LENGTH: f32 = 0.000_001;

/// ファイルの内容を返す関数。ファイルを開けなければ、内側の`Err`を返す。
pub(in crate::model) type ReadFile<'a> =
    dyn FnMut(&Path) -> Result<Result<Vec<u8>, FileError>, Error> + 'a;

/// 色の画像とアルファの画像のファイルに、それぞれ当てはまるか。
#[derive(Debug, Clone, Copy, Default)]
pub(in crate::model) struct ImageFiles {
    pub(in crate::model) color: bool,
    pub(in crate::model) alpha: bool,
}

/// 読み込んで、作る画像の形式に変換したテクスチャ。別のスレッドで用意できる。
pub(in crate::model) enum PreparedTexture {
    /// 画像がない。
    None,
    Loaded {
        /// テクスチャの名前。ログに使う。
        name: String,
        graph: Box<PreparedModelGraph>,
        semi_trans: bool,
        missing: ImageFiles,
    },
}

impl PreparedTexture {
    /// 画像を作る。
    pub(in crate::model) fn texture(self, dx: &Dx) -> Result<ModelTexture, Error> {
        Ok(match self {
            Self::None => ModelTexture::None,
            Self::Loaded {
                name,
                graph,
                semi_trans,
                missing,
            } => ModelTexture::Loaded {
                graph: graph
                    .graph(dx)
                    .inspect_err(|error| dx.write_logs(vec![failed_text(&name, error)]))?,
                semi_trans,
                missing,
            },
        })
    }
}

fn failed_text(name: &str, error: &Error) -> String {
    format!("モデルのテクスチャ「{name}」を読み込めません: {error}")
}

/// テクスチャの画像を読み込む。
pub(in crate::model) struct TextureLoader<'a, 'b> {
    loader: &'a Loader,
    support: &'a GraphSupport,
    read_file: &'a mut ReadFile<'b>,
    /// 開けなければ、白い画像を使わずに`Error`にするファイル。
    required: ImageFiles,
    /// 白い画像で代用したファイル。
    missing: ImageFiles,
}

impl<'a, 'b> TextureLoader<'a, 'b> {
    pub(in crate::model) fn new(
        loader: &'a Loader,
        support: &'a GraphSupport,
        read_file: &'a mut ReadFile<'b>,
        required: ImageFiles,
    ) -> Self {
        Self {
            loader,
            support,
            read_file,
            required,
            missing: ImageFiles::default(),
        }
    }

    /// `texture`の画像を読み込む。
    ///
    /// 開けないファイルは、`required`に含まれなければ、白い画像で代用する。
    pub(in crate::model) fn load(&mut self, texture: &Texture) -> Result<PreparedTexture, Error> {
        let result = self.load_graph(texture);
        if let Err(error) = &result {
            let text = failed_text(&texture.name, error);
            self.loader.log(format_args!("{text}"));
        }
        result
    }

    fn load_graph(&mut self, texture: &Texture) -> Result<PreparedTexture, Error> {
        self.missing = ImageFiles::default();
        let color_path = texture.color_file_path.as_deref();
        let color = color_path
            .map(|path| self.load_color(Path::new(path), texture.bmp32_all_zero_alpha_to_xrgb8))
            .transpose()?;
        let mut alpha = self.load_alpha(texture.alpha_file_path.as_deref(), color_path)?;
        let mut image = match (color, &alpha) {
            (Some(image), _) => image,
            (None, Some(alpha)) => white_image(alpha.width(), alpha.height())?.into(),
            (None, None) => return Ok(PreparedTexture::None),
        };
        if let Some(length) = texture.bump_image_next_pixel_length {
            let base_image = image.into_base_image()?;
            image = match normal_map(&base_image, length)? {
                Some(normal_map) => normal_map,
                None => base_image,
            }
            .into();
        }
        if texture.reverse {
            let mut base_image = image.into_base_image()?;
            base_image.reverse();
            image = base_image.into();
            if let Some(alpha) = &mut alpha {
                alpha.reverse();
            }
        }
        if let Some(mask) = &mut alpha {
            let (width, height) = (image.width(), image.height());
            if width > mask.width() || height > mask.height() {
                *mask = scale(mask, width, height)?;
            } else if (width, height) != (mask.width(), mask.height()) {
                image = scale(&image.into_base_image()?, mask.width(), mask.height())?.into();
            }
        }
        let semi_trans = alpha.is_some() || is_semi_trans(&image)?;
        let data = GraphData {
            image,
            alpha_mask: alpha,
            file_path: None,
        };
        let options = GraphOptions {
            trans_color: TransColor::None,
            ..Default::default()
        };
        let graph = PreparedModelGraph::new(self.support, data, options)?;
        Ok(PreparedTexture::Loaded {
            name: texture.name.clone(),
            graph: Box::new(graph),
            semi_trans,
            missing: self.missing,
        })
    }

    fn load_color(&mut self, path: &Path, all_zero_to_xrgb8: bool) -> Result<GraphImage, Error> {
        let mut file_image = (self.read_file)(path)?;
        if file_image.is_err()
            && let Some(path) = bin_path(path)
            && let Ok(bin_image) = (self.read_file)(&path)?
        {
            file_image = Ok(bin_image);
        }
        let file_image = match file_image {
            Ok(file_image) => file_image,
            Err(error) if self.required.color => return Err(CoreError::from(error).into()),
            Err(_) => {
                self.missing.color = true;
                return Ok(self.missing_image(path)?.into());
            }
        };
        let mut image = self
            .loader
            .create_graph_image_to_mem(&file_image, &LoadImageOptions::default())?;
        if all_zero_to_xrgb8
            && file_image.starts_with(b"BM")
            && let GraphImage::BaseImage(image) = &mut image
            && image.color_data() == ColorData::ARGB8
            && image.color_rows()?.flatten().all(|color| color.a == 0)
        {
            image.convert_color_data(ColorData::XRGB8)?;
        }
        Ok(image)
    }

    /// アルファの画像を読み込む。`path`がなければ、`color_path`に`_a`を付けたファイルを探す。
    fn load_alpha(
        &mut self,
        path: Option<&str>,
        color_path: Option<&str>,
    ) -> Result<Option<BaseImage>, Error> {
        let file_image = match (path, color_path) {
            (Some(path), _) => match (self.read_file)(Path::new(path))? {
                Ok(file_image) => file_image,
                Err(error) if self.required.alpha => return Err(CoreError::from(error).into()),
                Err(_) => {
                    self.missing.alpha = true;
                    return Ok(Some(self.missing_image(Path::new(path))?));
                }
            },
            (None, Some(color_path)) => {
                match (self.read_file)(Path::new(&alpha_mask_path(color_path)))? {
                    Ok(file_image) => file_image,
                    Err(_) => return Ok(None),
                }
            }
            (None, None) => return Ok(None),
        };
        self.loader
            .create_base_image_to_mem(&file_image, &LoadImageOptions::default())
            .map(Some)
    }

    /// 見つからないファイルの代わりに使う画像。
    fn missing_image(&self, path: &Path) -> Result<BaseImage, ImageError> {
        self.loader.log(format_args!(
            "モデルのテクスチャの画像`{}`がないため、白い画像を使います",
            path.display()
        ));
        white_image(8, 8)
    }
}

/// 画像を、半透明とみなすか。圧縮した画像は、展開せずに形式で決める。
fn is_semi_trans(image: &GraphImage) -> Result<bool, ImageError> {
    let alpha = match image {
        GraphImage::BaseImage(image) => image.check_pixel_alpha(),
        GraphImage::TextureImage(image) => match image.format() {
            TextureFormat::Compressed(format) => return Ok(format != CompressedFormat::Dxt1),
            TextureFormat::Normal(_) => image.convert_normal_format(0, 0)?.check_pixel_alpha(),
        },
    };
    Ok(alpha == PixelAlpha::Translucent)
}

/// 名前が`.bmp`で終わるとき、`.bin`に変えた名前。
fn bin_path(path: &Path) -> Option<PathBuf> {
    path.extension()?
        .eq_ignore_ascii_case("bmp")
        .then(|| path.with_extension("bin"))
}

/// 拡張子の前に`_a`を付けた名前。利用者の関数に渡すため、区切り文字を変えない。
fn alpha_mask_path(path: &str) -> String {
    let name_start = path.rfind(['/', '\\', ':']).map_or(0, |index| index + 1);
    let extension_start = path[name_start..]
        .rfind('.')
        .map_or(path.len(), |index| name_start + index);
    let (stem, extension) = path.split_at(extension_start);
    format!("{stem}_a{extension}")
}

fn white_image(width: u32, height: u32) -> Result<BaseImage, ImageError> {
    let mut image = BaseImage::new(width, height, ColorData::XRGB8)?;
    image.fill(ColorU8::new(255, 255, 255, 255));
    Ok(image)
}

/// 赤の成分を高さとみなして、法線マップを作る。
///
/// 隣の画素は右と下で、端では反対側の端になる。`next_pixel_length`は、高さの最大値を1としたときの隣との距離。
///
/// 赤、緑、青を持つ画像に灰色でない画素があれば、すでに法線マップとみなし、`None`を返す。
/// パレットを使う画像では、色を調べない。
fn normal_map(image: &BaseImage, next_pixel_length: f32) -> Result<Option<BaseImage>, ImageError> {
    let has_colors = match image.color_data() {
        ColorData::Palette8 { .. } => false,
        ColorData::Packed(_) => true,
        ColorData::Channels(format) => format.channel_num() >= 3,
    };
    let length = if next_pixel_length > MIN_NEXT_PIXEL_LENGTH {
        f64::from(next_pixel_length.min(f32::MAX))
    } else {
        // 非数も含む。
        f64::from(MIN_NEXT_PIXEL_LENGTH)
    };
    let mut normal_map = BaseImage::new(image.width(), image.height(), ColorData::XRGB8)?;
    let (width, height) = (image.rect().right, image.rect().bottom);
    for y in 0..height {
        for x in 0..width {
            let color = image.get_pixel(x, y)?;
            if has_colors && (color.r != color.g || color.r != color.b) {
                return Ok(None);
            }
            let right = image.get_pixel((x + 1) % width, y)?.r;
            let bottom = image.get_pixel(x, (y + 1) % height)?.r;
            let slope = |next: u8| (f64::from(next) - f64::from(color.r)) / 255.0;
            // (length, 0, slope(right))と(0, length, slope(bottom))の外積を、lengthで割ったもの。
            let normal = [-slope(right), -slope(bottom), length];
            let size = normal.iter().map(|v| v * v).sum::<f64>().sqrt();
            let [r, g, b] = normal.map(|v| (((v / size) as f32 + 1.0) * 127.5) as u8);
            normal_map.set_pixel(x, y, ColorU8::new(r, g, b, 255))?;
        }
    }
    Ok(Some(normal_map))
}

/// 画像を拡大縮小する。周りの4つの画素を、線形に補間する。
fn scale(image: &BaseImage, width: u32, height: u32) -> Result<BaseImage, ImageError> {
    let mut image = Cow::Borrowed(image);
    if image.palette().is_some() {
        image.to_mut().convert_color_data(ColorData::ARGB8)?;
    }
    let mut scaled = BaseImage::new(width, height, image.color_data())?;
    let xs: Vec<_> = scale_positions(image.width(), width).collect();
    for (y, [top, bottom], v) in scale_positions(image.height(), height) {
        for &(x, [left, right], u) in &xs {
            let row = |y| {
                Ok::<_, ImageError>(lerp(
                    image.get_pixel_f(left, y)?,
                    image.get_pixel_f(right, y)?,
                    u,
                ))
            };
            scaled.set_pixel_f(x, y, lerp(row(top)?, row(bottom)?, v))?;
        }
    }
    Ok(scaled)
}

/// `source`個の画素を`dest`個に拡大縮小するときの、出力の座標、補間する2つの画素の座標、2つ目の画素の割合。
fn scale_positions(source: u32, dest: u32) -> impl Iterator<Item = (i32, [i32; 2], f32)> {
    (0..dest).map(move |index| {
        let position = f64::from(index) * f64::from(source) / f64::from(dest);
        let first = position as u32;
        let second = (first + 1).min(source - 1);
        let rate = position.fract() as f32;
        (index as i32, [first as i32, second as i32], rate)
    })
}

fn lerp(from: ColorF, to: ColorF, rate: f32) -> ColorF {
    let lerp = |from: f32, to: f32| from + (to - from) * rate;
    ColorF::new(
        lerp(from.r, to.r),
        lerp(from.g, to.g),
        lerp(from.b, to.b),
        lerp(from.a, to.a),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 名前がbmpで終わるときだけbinに変える() {
        for (path, expected) in [
            ("a.bmp", Some("a.bin")),
            ("dir.x/絵.BmP", Some("dir.x/絵.bin")),
            ("a.png", None),
            ("bmp", None),
            ("a.bmp.png", None),
        ] {
            assert_eq!(
                bin_path(Path::new(path)).as_deref(),
                expected.map(Path::new)
            );
        }
    }

    #[test]
    fn 区切り文字を変えずにアルファの画像の名前を作る() {
        for (path, expected) in [
            ("a.png", "a_a.png"),
            ("絵/a.b.png", "絵/a.b_a.png"),
            (r"x\絵.png", r"x\絵_a.png"),
            ("x.y/絵", "x.y/絵_a"),
            (r"x.y\絵", r"x.y\絵_a"),
            ("c:絵", "c:絵_a"),
            ("", "_a"),
        ] {
            assert_eq!(alpha_mask_path(path), expected);
        }
    }

    #[test]
    fn 拡大縮小で補間する画素を求める() {
        // 元の座標は、出力の座標×(元の大きさ÷出力の大きさ)。最後の画素の次は、最後の画素を使う。
        let positions = |source, dest| scale_positions(source, dest).collect::<Vec<_>>();
        assert_eq!(
            positions(2, 4),
            [
                (0, [0, 1], 0.0),
                (1, [0, 1], 0.5),
                (2, [1, 1], 0.0),
                (3, [1, 1], 0.5)
            ]
        );
        assert_eq!(positions(4, 2), [(0, [0, 1], 0.0), (1, [2, 3], 0.0)]);
        assert_eq!(positions(1, 2), [(0, [0, 0], 0.0), (1, [0, 0], 0.5)]);
    }
}
