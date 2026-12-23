//! ソフトウェア画像。

use dxrust_core::BaseImage;

/// 画面やGPUを使わずに、CPUで画素を読み書きする画像です。DxLibのソフトウェアイメージハンドルに当たります。
///
/// [`BaseImage`]の別名です。DxLibでは`BASEIMAGE`とハンドルに同じ処理が2組ありますが、dxrustでは区別しません。
/// 値が破棄されると、画素も解放します。別のスレッドに渡せます。
///
/// 主な関数との対応は次のとおりです。
///
/// | DxLib | dxrust |
/// |---|---|
/// | `MakeSoftImage`、`MakeARGB8ColorSoftImage`など | [`SoftImage::new`](BaseImage::new)に[`ColorData`](crate::ColorData)を渡す |
/// | `LoadSoftImage`、`LoadSoftImageToMem` | [`Dx::create_base_image_to_file`](crate::Dx::create_base_image_to_file)、[`create_base_image_to_mem`](crate::Dx::create_base_image_to_mem) |
/// | `LoadARGB8ColorSoftImage`、`LoadXRGB8ColorSoftImage` | 同じ関数の[`LoadImageOptions::color_data`](crate::LoadImageOptions::color_data)に形式を指定する |
/// | `DrawPixelSoftImage`、`GetPixelSoftImage` | [`set_pixel`](BaseImage::set_pixel)、[`get_pixel`](BaseImage::get_pixel) |
/// | `DrawPixelSoftImage_Unsafe_ARGB8`、`GetPixelSoftImage_Unsafe_ARGB8`など | [`color_rows_mut`](BaseImage::color_rows_mut)、[`color_rows`](BaseImage::color_rows) |
/// | `GetImageAddressSoftImage`、`GetPitchSoftImage` | [`rows_mut`](BaseImage::rows_mut)、[`data_mut`](BaseImage::data_mut)、[`pitch`](BaseImage::pitch) |
/// | `BltSoftImage`、`BltSoftImageWithAlphaBlend`など | [`blt`](BaseImage::blt)、[`blt_rect`](BaseImage::blt_rect)、[`blt_with_alpha_blend`](BaseImage::blt_with_alpha_blend)など |
/// | `SaveSoftImageToPng`など | [`Dx::save_base_image_to_png`](crate::Dx::save_base_image_to_png)など |
/// | `DeleteSoftImage`、`InitSoftImage` | 不要。値の破棄で解放する |
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{ColorData, LoadImageOptions, SoftImage, get_color};
///
/// // 左から右へ赤くなる背景を作る。
/// let mut canvas = SoftImage::new(256, 64, ColorData::ARGB8)?;
/// for row in canvas.color_rows_mut()? {
///     for (x, pixel) in row.iter_mut().enumerate() {
///         *pixel = get_color(x as u8, 0, 0);
///     }
/// }
///
/// // 画像をアルファに応じて重ね、保存する。
/// let options = LoadImageOptions {
///     color_data: Some(ColorData::ARGB8),
///     ..Default::default()
/// };
/// let player = dx.create_base_image_to_file("player.png", &options)?;
/// player.blt_with_alpha_blend(player.rect(), &mut canvas, 100, 16, 255)?;
/// dx.save_base_image_to_png("result.png", &canvas, 6)?;
/// # Ok(())
/// # }
/// ```
#[doc(alias = "InitSoftImage")]
#[doc(alias = "DeleteSoftImage")]
pub type SoftImage = BaseImage;
