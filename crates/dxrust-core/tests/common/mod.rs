//! 結合試験の共通処理。

use dxrust_core::{BaseImage, ColorData, ColorU8};

/// `0xAARRGGBB`の値を並べて、ARGB8のイメージを作る。
#[allow(dead_code)]
pub fn argb_image(width: u32, pixels: &[u32]) -> BaseImage {
    let height = pixels.len() as u32 / width;
    let data = pixels
        .iter()
        .flat_map(|pixel| pixel.to_le_bytes())
        .collect();
    BaseImage::from_raw(width, height, ColorData::ARGB8, width as usize * 4, data).unwrap()
}

/// 全ての画素を、`0xAARRGGBB`の値で返す。
#[allow(dead_code)]
pub fn argb_pixels(image: &BaseImage) -> Vec<u32> {
    let rect = image.rect();
    (0..rect.bottom)
        .flat_map(|y| (0..rect.right).map(move |x| (x, y)))
        .map(|(x, y)| image.get_pixel(x, y).unwrap().to_argb())
        .collect()
}

/// 1画素のイメージを作り、画素のバイト列を設定する。
#[allow(dead_code)]
pub fn pixel_image(color_data: ColorData, bytes: &[u8]) -> BaseImage {
    let mut image = BaseImage::new(1, 1, color_data).unwrap();
    image.data_mut()[..bytes.len()].copy_from_slice(bytes);
    image
}

/// 1画素のイメージの、画素のバイト列を返す。
#[allow(dead_code)]
pub fn pixel_bytes(image: &BaseImage) -> &[u8] {
    &image.data()[..image.color_data().pixel_byte()]
}

#[allow(dead_code)]
pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> ColorU8 {
    ColorU8::new(r, g, b, a)
}
