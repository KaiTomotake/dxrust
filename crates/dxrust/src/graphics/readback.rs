//! 描いた内容の読み取りと保存、領域の塗りつぶし、イメージの描画。

use std::path::Path;

use dxrust_codec::image::jpeg::JpegSampling;
use dxrust_core::{
    BaseImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    ColorU8,
    Error as CoreError,
    ImageData,
    ImageDataMut,
    ImageError,
    TextureFormat,
};
use windows::Win32::Graphics::Direct3D11::D3D11_FLOAT32_TO_INTEGER_TOLERANCE_IN_ULP;

use super::{
    Graphics,
    batch::rectangle,
    graph::{Graph, image_error, read_texture, texture_format},
    graph_options::GraphOptions,
    paint::{Span, connected_spans},
    render_target::{DrawScreen, check_rect, moved_rect},
    screen::Screen,
    state::DrawState,
};
use crate::{Dx, Error, Rect};

/// 1回の`draw_vertices`に渡す、塗りつぶす範囲の数。
const PAINT_SPAN_NUM: usize = 2048;

/// [`Dx::save_draw_screen`]と[`Dx::save_draw_valid_graph`]で保存する、画像ファイルの形式です。`DX_IMAGESAVETYPE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ImageSaveType {
    /// 24ビットのBMP。アルファは保存しません。
    #[default]
    #[doc(alias = "DX_IMAGESAVETYPE_BMP")]
    Bmp,
    /// DDS。画素の形式を変えずに保存します。
    #[doc(alias = "DX_IMAGESAVETYPE_DDS")]
    Dds,
    /// PNG。アルファを持つ画像では、アルファも保存します。
    #[doc(alias = "DX_IMAGESAVETYPE_PNG")]
    Png {
        /// 圧縮率。0なら圧縮せず、1が最も速く、9が最も小さくなります。DxLibの既定値は6に当たります。
        compression_level: u8,
    },
    /// JPEG。アルファは保存しません。
    #[doc(alias = "DX_IMAGESAVETYPE_JPEG")]
    Jpeg {
        /// 画質。0から100で、大きいほど元の画像に近くなります。DxLibの既定値は80です。
        quality: u8,
        /// 色差の成分の間引き方。
        sampling: JpegSampling,
    },
}

impl DrawScreen {
    /// 画素の形式。`screen`は、描画先の資源。
    fn color_data(&self, screen: &Screen) -> Result<ColorData, ImageError> {
        let format = match self {
            Self::Back | Self::Front => return Ok(ChannelFormat::new(4, ChannelType::U8)?.into()),
            Self::Graph(graph) => Some(graph.resource().texture.format),
            Self::GraphSurface(surface) => Some(surface.graph.resource().texture.format),
            Self::External(_) => texture_format(screen.format()),
        };
        match format {
            Some(TextureFormat::Normal(color_data)) => Ok(color_data),
            _ => Err(ImageError::UnsupportedFormat),
        }
    }
}

impl Graphics {
    /// 先に呼ばれた描画を済ませ、`texture`に最新の内容がある、現在の描画先を返す。
    ///
    /// マルチサンプルでなければ、ミップマップは作り直さない。
    fn read_screen(&self) -> Result<Screen, Error> {
        let screen = self.screen()?;
        if screen.is_multi_sample() {
            screen.resolve(&self.device);
        }
        Ok(screen)
    }

    /// 現在の描画先の`rect`の画素を、描画先の形式のまま読み込む。
    pub(super) fn read_draw_screen(&self, rect: Rect) -> Result<BaseImage, Error> {
        let screen = self.read_screen()?;
        check_rect(screen.size(), rect)?;
        let color_data = self
            .draw_screen()
            .color_data(&screen)
            .map_err(image_error)?;
        read_texture(
            self,
            &screen.texture,
            screen.subresource(),
            rect,
            color_data,
        )
    }

    /// 現在の描画先の1画素を読み込む。
    fn read_pixel(&self, x: i32, y: i32) -> Result<BaseImage, Error> {
        let rect = Rect::new(x, y, x.saturating_add(1), y.saturating_add(1));
        self.read_draw_screen(rect).map_err(|error| match error {
            Error::Core(CoreError::Image(ImageError::InvalidRect(_))) => {
                image_error(ImageError::OutOfRange { x, y })
            }
            error => error,
        })
    }
}

/// 描画先の画素が、指定した色と同じかを調べる方法。描画先の形式にある色の成分だけを比べる。
struct ColorMatcher {
    /// 赤、緑、青の順。描画先の形式にある成分だけ。
    channels: Vec<ChannelMatcher>,
}

struct ChannelMatcher {
    /// 1.0を何段階に分けて比べるか。
    scale: f32,
    /// 指定した色の段階。
    key: f32,
    /// 同じ色とみなす、`key`との差。
    tolerance: f32,
    /// `R5G6B5`では、指定した色の下位のビットを切り捨てた段階。この段階も、同じ色とみなす。
    truncated: Option<f32>,
}

impl ColorMatcher {
    fn new(color_data: ColorData, key: ColorF) -> Self {
        let channel_num = match color_data {
            ColorData::Channels(format) => usize::from(format.channel_num()).min(3),
            _ => 3,
        };
        let channels = [(key.r, 5), (key.g, 6), (key.b, 5)]
            .into_iter()
            .take(channel_num)
            .map(|(key, bits)| {
                let key = clamp(key);
                if color_data == ColorData::R5G6B5 {
                    let scale = ((1 << bits) - 1) as f32;
                    ChannelMatcher {
                        scale,
                        key: key * scale,
                        // Direct3D 11が、描く色を整数の形式に直すときに認めている誤差。
                        tolerance: D3D11_FLOAT32_TO_INTEGER_TOLERANCE_IN_ULP,
                        // CPUで変換した画素と、同じように変換するGPUで描いた画素。
                        truncated: Some(f32::from((key * 255.0).round() as u8 >> (8 - bits))),
                    }
                } else {
                    // 指定する色は、8ビットの段階を持つ。
                    ChannelMatcher {
                        scale: 255.0,
                        key: key * 255.0,
                        tolerance: 0.5,
                        truncated: None,
                    }
                }
            })
            .collect();
        Self { channels }
    }

    fn is_same(&self, pixel: ColorF) -> bool {
        (self.channels.iter())
            .zip([pixel.r, pixel.g, pixel.b])
            .all(|(channel, value)| {
                let value = clamp(value) * channel.scale;
                (value - channel.key).abs() <= channel.tolerance
                    || channel.truncated == Some(value.round())
            })
    }
}

/// 表示するときと同じく、0から1の外の値を端の値に、数でない値を0にする。
fn clamp(value: f32) -> f32 {
    if value > 0.0 { value.min(1.0) } else { 0.0 }
}

/// 描いた内容の読み取りと保存、領域の塗りつぶしの関数です。
///
/// 読み取る関数は、GPUの処理が終わるのを待つため、時間がかかります。
/// マルチサンプルの描画先では、1画素の中の点の色を平均したものを読みます。
impl Dx {
    /// 現在の描画先の、1つの画素の色を返します。`GetPixel`と`GetPixelDX`に当たります。
    ///
    /// アルファは必ず255です。アルファも読むには、[`Dx::get_pixel_f`]を使います。
    /// 描画先の形式にない色の成分は255です。小数の形式では、0から1の外の値を端の値にします。
    ///
    /// 呼ぶたびにGPUの処理を待ちます。続けて多くの画素を読むときは、[`Dx::get_draw_screen_base_image`]を使ってください。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::get_color;
    ///
    /// if dx.get_pixel(100, 50)? == get_color(255, 0, 0) {
    ///     println!("赤い画素です");
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - 座標が描画先の外のとき: [`ImageError::OutOfRange`]
    /// - 描画を使わない設定のとき、シャドウマップに描いている間([`Dx::shadow_map_draw`])に呼んだとき、
    ///   先に呼んだ描画に失敗したとき、画素を読み込めないとき: [`Error::Graphics`]
    #[doc(alias = "GetPixel")]
    #[doc(alias = "GetPixelDX")]
    pub fn get_pixel(&self, x: i32, y: i32) -> Result<ColorU8, Error> {
        let graphics = self.enter().graphics.get()?;
        let color = graphics.read_pixel(x, y)?.get_pixel(0, 0);
        Ok(ColorU8 {
            a: 255,
            ..color.map_err(image_error)?
        })
    }

    /// 現在の描画先の、1つの画素の色を小数で返します。`GetPixelF`に当たります。
    ///
    /// 整数の形式では、各成分の最大値が1.0になります。小数の形式の値は、0から1の外の値もそのまま返します。
    /// 描画先の形式にない成分は1.0です。
    ///
    /// # Errors
    ///
    /// [`Dx::get_pixel`]と同じです。
    #[doc(alias = "GetPixelF")]
    pub fn get_pixel_f(&self, x: i32, y: i32) -> Result<ColorF, Error> {
        let graphics = self.enter().graphics.get()?;
        let color = graphics.read_pixel(x, y)?.get_pixel_f(0, 0);
        color.map_err(image_error)
    }

    /// 現在の描画先の`rect`の画素を、イメージにして返します。`GetDrawScreenBaseImage`と`GetDrawScreenSoftImage`に当たります。
    ///
    /// 形式は描画先と同じです。裏画面と表画面では、8ビットの4成分の[`ColorData::Channels`]です。
    /// アルファもそのまま読みます。裏画面のアルファは表示に使わない値で、
    /// [`Dx::set_background_color`]や描いたものによって変わります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::Rect;
    ///
    /// let image = dx.get_draw_screen_base_image(Rect::new(0, 0, 64, 32))?;
    /// println!("左上の色は{:?}です", image.get_pixel(0, 0)?);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - `rect`が空か、描画先からはみ出すとき: [`ImageError::InvalidRect`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 描画を使わない設定のとき、シャドウマップに描いている間([`Dx::shadow_map_draw`])に呼んだとき、
    ///   先に呼んだ描画に失敗したとき、画素を読み込めないとき: [`Error::Graphics`]
    #[doc(alias = "GetDrawScreenBaseImage")]
    #[doc(alias = "GetDrawScreenSoftImage")]
    pub fn get_draw_screen_base_image(&self, rect: Rect) -> Result<BaseImage, Error> {
        self.enter().graphics.get()?.read_draw_screen(rect)
    }

    /// 現在の描画先の`rect`の画素を、`dest`の左上が`(dest_x, dest_y)`の範囲に写します。
    /// `GetDrawScreenBaseImageDestPos`と`GetDrawScreenSoftImageDestPos`に当たります。
    ///
    /// 形式が違えば、[`BaseImage::blt_rect`]と同じように変換します。
    ///
    /// # Errors
    ///
    /// - 写す先が`dest`からはみ出すとき: 値が写す先の範囲の[`ImageError::InvalidRect`]
    /// - ほかは、[`Dx::get_draw_screen_base_image`]と同じです。
    ///
    /// 失敗したときは、`dest`を変えません。
    #[doc(alias = "GetDrawScreenBaseImageDestPos")]
    #[doc(alias = "GetDrawScreenSoftImageDestPos")]
    pub fn get_draw_screen_base_image_dest_pos<D: ImageDataMut>(
        &self,
        rect: Rect,
        dest: &mut BaseImage<D>,
        dest_x: i32,
        dest_y: i32,
    ) -> Result<(), Error> {
        let graphics = self.enter().graphics.get()?;
        check_rect(graphics.screen()?.size(), rect)?;
        let size = (dest.width(), dest.height());
        check_rect(size, moved_rect(rect, (dest_x, dest_y)))?;
        graphics.read_draw_screen(rect)?.blt(dest, dest_x, dest_y);
        Ok(())
    }

    /// 現在の描画先の`rect`の画素を、`graph`の全体に写します。`GetDrawScreenGraph`に当たります。
    ///
    /// アルファも写します。描画の設定は使いません。`graph`にミップマップがあれば、作り直します。
    /// ただし、小さいミップマップを描画先にした画像では変わりません
    /// ([`ScreenOptions::mip_levels`](crate::ScreenOptions::mip_levels))。
    ///
    /// 形式が違えば変換します。描画先にない色の成分は0、アルファは最大値になります。
    /// `graph`が描画先にできない画像([`Dx::make_graph`]など)のときは、表せない細かさの値を切り捨てます。
    /// また、GPUの処理が終わるのを待つため、時間がかかります。
    ///
    /// 裏画面のアルファは表示に使わない値で、0のことがあります。透過を無効にして描くか、アルファを使わない画像に写してください。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::Rect;
    ///
    /// let graph = dx.make_screen(100, 80, false)?;
    /// dx.get_draw_screen_graph(Rect::new(20, 10, 120, 90), &graph)?;
    /// dx.draw_graph(200, 0, &graph, false)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - `rect`と`graph`の大きさが違うときと、`graph`が、現在の描画先と同じテクスチャを使う画像か、
    ///   キューブマップのとき: [`CoreError::InvalidArgument`]
    /// - `rect`が空か、描画先からはみ出すとき: [`ImageError::InvalidRect`]
    /// - `graph`が圧縮形式のとき: [`ImageError::UnsupportedFormat`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    /// - 描画を使わない設定のとき、シャドウマップに描いている間([`Dx::shadow_map_draw`])に呼んだとき、
    ///   描画か、画素の読み込みに失敗したとき: [`Error::Graphics`]
    #[doc(alias = "GetDrawScreenGraph")]
    pub fn get_draw_screen_graph(&self, rect: Rect, graph: &Graph) -> Result<(), Error> {
        let inner = self.enter();
        let resource = graph.get(inner)?;
        let graphics = inner.graphics.get()?;
        let invalid = |reason| Err(CoreError::invalid_argument("graph", reason).into());
        let screen = graphics.read_screen()?;
        check_rect(screen.size(), rect)?;
        let dest = &resource.texture;
        if dest.cube_map {
            return invalid("キューブマップは使えません");
        }
        if dest.gpu()?.texture == screen.texture {
            return invalid("現在の描画先と同じテクスチャの画像には写せません");
        }
        if resource.size() != (rect.width(), rect.height()) {
            return invalid("写す範囲と同じ大きさの画像が必要です");
        }
        let area = resource.area.pixels;
        let position = (area.left, area.top);
        let Some(dest_screen) = &dest.screen()? else {
            let image = graphics.read_draw_screen(rect)?;
            return graphics.write_converted(image, dest, position);
        };
        // GPUだけで写せる。
        let device = &graphics.device;
        let work;
        let source = if screen.is_first_part() {
            &screen
        } else {
            // 画像のほかの面と小さいミップマップは、そのままではシェーダーから読めない。
            work = screen.new_work(device, false)?;
            screen.copy_part_to(device, &work, rect);
            &work
        };
        let view = source.readable_view()?;
        graphics
            .batch
            .copy(device, dest_screen, position, view, source.size(), rect)?;
        dest_screen.resolve(device);
        Ok(())
    }

    /// 現在の描画先の`rect`の画素を、画像ファイルに保存します。`SaveDrawScreen`に当たります。
    ///
    /// 裏画面と表画面は、アルファのない画像として保存します。画像を描画先にしているときは、アルファを保存できる形式では、
    /// アルファも保存します。同じ名前のファイルがあれば上書きします。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{ImageSaveType, Rect};
    ///
    /// let (width, height) = dx.draw_screen_size();
    /// let rect = Rect::new(0, 0, width as i32, height as i32);
    /// let png = ImageSaveType::Png {
    ///     compression_level: 6,
    /// };
    /// dx.save_draw_screen(rect, "screen.png", png)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - 画素を読み込めないとき: [`Dx::get_draw_screen_base_image`]と同じエラー
    /// - 保存できないとき: 形式に応じて、[`Dx::save_base_image_to_bmp`]、[`Dx::save_base_image_to_dds`]、
    ///   [`Dx::save_base_image_to_png`]、[`Dx::save_base_image_to_jpeg`]と同じエラー
    #[doc(alias = "SaveDrawScreen")]
    #[doc(alias = "SaveDrawScreenToBMP")]
    #[doc(alias = "SaveDrawScreenToDDS")]
    #[doc(alias = "SaveDrawScreenToJPEG")]
    #[doc(alias = "SaveDrawScreenToPNG")]
    pub fn save_draw_screen(
        &self,
        rect: Rect,
        path: impl AsRef<Path>,
        save_type: ImageSaveType,
    ) -> Result<(), Error> {
        let graphics = self.enter().graphics.get()?;
        let mut image = graphics.read_draw_screen(rect)?;
        if graphics.draw_screen().is_main() {
            image
                .convert_color_data(ColorData::XRGB8)
                .map_err(image_error)?;
        }
        self.save_image(path.as_ref(), &image, save_type)
    }

    /// `graph`の`rect`の画素を、画像ファイルに保存します。`SaveDrawValidGraph`に当たります。
    ///
    /// 描画先にできない画像でもかまいません。アルファを保存できる形式では、アルファも保存します。
    /// 同じ名前のファイルがあれば上書きします。
    ///
    /// 最も大きいミップマップの、キューブマップでは最初の面の、`rect`の部分だけを保存します。ただし、`rect`が画像の全体で、
    /// 形式が[`ImageSaveType::Dds`]なら、すべての面とミップマップを保存します。
    ///
    /// # Errors
    ///
    /// - `rect`が空か、`graph`からはみ出すとき: [`ImageError::InvalidRect`]
    /// - `graph`が圧縮形式のとき: [`ImageError::UnsupportedFormat`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    /// - 描画を使わない設定のとき、先に呼んだ描画に失敗したとき、画素を読み込めないとき: [`Error::Graphics`]
    /// - 保存できないとき: [`Dx::save_draw_screen`]と同じエラー
    #[doc(alias = "SaveDrawValidGraph")]
    #[doc(alias = "SaveDrawValidGraphToBMP")]
    #[doc(alias = "SaveDrawValidGraphToDDS")]
    #[doc(alias = "SaveDrawValidGraphToJPEG")]
    #[doc(alias = "SaveDrawValidGraphToPNG")]
    pub fn save_draw_valid_graph(
        &self,
        graph: &Graph,
        rect: Rect,
        path: impl AsRef<Path>,
        save_type: ImageSaveType,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let resource = graph.get(inner)?;
        let graphics = inner.graphics.get()?;
        check_rect(resource.size(), rect)?;
        let texture = &resource.texture;
        let whole = resource.uses_whole_texture() && rect == texture.rect();
        if whole && save_type == ImageSaveType::Dds {
            return self.save_texture_image_to_dds(path, &texture.read_all(&graphics)?);
        }
        let area = resource.area.pixels;
        let rect = moved_rect(rect, (area.left + rect.left, area.top + rect.top));
        self.save_image(path.as_ref(), &texture.read(&graphics, rect)?, save_type)
    }

    fn save_image(
        &self,
        path: &Path,
        image: &BaseImage,
        save_type: ImageSaveType,
    ) -> Result<(), Error> {
        match save_type {
            ImageSaveType::Bmp => self.save_base_image_to_bmp(path, image),
            ImageSaveType::Dds => self.save_base_image_to_dds(path, image),
            ImageSaveType::Png { compression_level } => {
                self.save_base_image_to_png(path, image, compression_level)
            }
            ImageSaveType::Jpeg { quality, sampling } => {
                self.save_base_image_to_jpeg(path, image, quality, sampling)
            }
        }
    }

    /// イメージを、左上が`(x, y)`になるように描きます。`DrawBaseImage`と`DrawSoftImage`に当たります。
    ///
    /// アルファを持つ形式では、透過を有効にして描きます。ほかの設定は、[`Dx::draw_graph`]と同じように使います。
    ///
    /// 呼ぶたびにテクスチャを作ります。同じイメージを何度も描くときは、[`Dx::create_graph`]で画像にしてください。
    ///
    /// # Errors
    ///
    /// [`Dx::create_graph`]と[`Dx::draw_graph`]と同じです。
    #[doc(alias = "DrawBaseImage")]
    #[doc(alias = "DrawSoftImage")]
    pub fn draw_base_image<D: ImageData>(
        &self,
        x: i32,
        y: i32,
        image: &BaseImage<D>,
    ) -> Result<(), Error> {
        let graph = self.create_graph(image, &GraphOptions::default())?;
        self.draw_graph(x, y, &graph, image.color_data().has_alpha())
    }

    /// 現在の描画先の、`position`の画素とつながった範囲を、`color`で塗りつぶします。`Paint`に当たります。
    ///
    /// `boundary_color`が`Some`なら、その色の画素で囲まれた範囲を塗ります。`None`なら、`position`の画素と
    /// 同じ色の範囲を塗ります。画素は、上下左右の4方向につながります。
    ///
    /// 描く範囲([`Dx::set_draw_area`])の外は、調べることも塗ることもしません。`position`が範囲の外か、
    /// 境界の色の画素なら、何もしません。
    ///
    /// 色を比べるときは、アルファと、描画先の形式にない成分を無視します。[`ColorData::R5G6B5`]の描画先では、
    /// 指定した色を描いたときになりうる段階の画素を、同じ色とみなします。小数の描画先では、0から1の外の値を端の値とみなし、
    /// 8ビットの色の0.5段階までの違いを、同じ色とみなします。
    ///
    /// 色とアルファを、混ぜずにそのまま書き込みます。描画の設定のうち、描く範囲とマスク画面だけを使います。
    /// マスク画面([`Dx::create_mask_screen`])は、塗る画素だけに働き、つながりを調べるときには使いません。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{ShapeStyle, get_color};
    ///
    /// let white = get_color(255, 255, 255);
    /// dx.draw_circle((160, 120), 50, white, ShapeStyle::Line(1))?;
    /// dx.paint((160, 120), get_color(0, 0, 255), Some(white))?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 描画を使わない設定のとき、シャドウマップに描いている間([`Dx::shadow_map_draw`])に呼んだとき、
    ///   描画か、画素の読み込みに失敗したとき: [`Error::Graphics`]
    #[doc(alias = "Paint")]
    pub fn paint(
        &self,
        position: (i32, i32),
        color: ColorU8,
        boundary_color: Option<ColorU8>,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        let size = graphics.screen()?.size();
        let area = inner.graphics.draw_setting().area_in(size);
        if !area.contains_point(position) {
            return Ok(());
        }
        let image = graphics.read_draw_screen(area)?;
        let start = (position.0 - area.left, position.1 - area.top);
        let spans = paint_spans(&image, start, boundary_color).map_err(image_error)?;
        for spans in spans.chunks(PAINT_SPAN_NUM) {
            let vertices: Vec<_> = spans
                .iter()
                .flat_map(|&Span { y, left, right }| {
                    let (left, right) = (area.left + left as i32, area.left + right as i32);
                    let top = area.top + y as i32;
                    let position = [left, top, right, top + 1].map(|value| value as f32);
                    rectangle(position, [0.0; 4], color)
                })
                .collect();
            graphics.draw_vertices(&DrawState::copy(), graphics.batch.white(), &vertices)?;
        }
        Ok(())
    }
}

/// `image`の、`start`から塗る範囲。`start`は`image`の内側でなければならない。
fn paint_spans(
    image: &BaseImage,
    start: (i32, i32),
    boundary_color: Option<ColorU8>,
) -> Result<Vec<Span>, ImageError> {
    let (key, open_if_same) = match boundary_color {
        Some(ColorU8 { b, g, r, a }) => {
            let [r, g, b, a] = [r, g, b, a].map(|value| f32::from(value) / 255.0);
            (ColorF::new(r, g, b, a), false)
        }
        None => (image.get_pixel_f(start.0, start.1)?, true),
    };
    let matcher = ColorMatcher::new(image.color_data(), key);
    let (width, height) = (image.width() as usize, image.height() as usize);
    let bytes = width * height;
    let mut open = Vec::new();
    open.try_reserve_exact(bytes)
        .map_err(|_| ImageError::OutOfMemory { bytes })?;
    for y in 0..image.height() as i32 {
        for x in 0..image.width() as i32 {
            open.push(matcher.is_same(image.get_pixel_f(x, y)?) == open_if_same);
        }
    }
    connected_spans(open, width, (start.0 as usize, start.1 as usize))
}
