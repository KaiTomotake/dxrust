//! 描画の試験で使う、画像の作成と画素の計算。

#![allow(dead_code, reason = "試験の実行ファイルごとに、使う関数が異なるため")]

use dxrust::{
    BaseImage,
    ColorData,
    ColorU8,
    Dx,
    Graph,
    testing::{Image, read_back_screen},
};

use super::TempDir;

/// 画素の値。赤、緑、青、アルファの順。
pub type Rgba = [u8; 4];

pub fn color([r, g, b, a]: Rgba) -> ColorU8 {
    ColorU8::new(r, g, b, a)
}

pub fn rgba(ColorU8 { b, g, r, a }: ColorU8) -> Rgba {
    [r, g, b, a]
}

/// `pixels`を並べた、`color_data`のイメージを作る。
pub fn base_image(color_data: ColorData, width: u32, pixels: &[Rgba]) -> BaseImage {
    let height = pixels.len() as u32 / width;
    let mut image = BaseImage::new(width, height, color_data).unwrap();
    for (i, &pixel) in pixels.iter().enumerate() {
        let (x, y) = (i as u32 % width, i as u32 / width);
        image.set_pixel(x as i32, y as i32, color(pixel)).unwrap();
    }
    image
}

/// `pixels`を並べた画像を、`color_data`の形式のファイルから読み込む。
pub fn load(dx: &Dx, color_data: ColorData, width: u32, pixels: &[Rgba]) -> Graph {
    let dir = TempDir::new();
    let path = dir.0.join("image.dds");
    dx.save_base_image_to_dds(&path, &base_image(color_data, width, pixels))
        .unwrap();
    dx.load_graph(&path).unwrap()
}

/// アルファを持つ画像を作る。
pub fn alpha_graph(dx: &Dx, width: u32, pixels: &[Rgba]) -> Graph {
    load(dx, ColorData::ARGB8, width, pixels)
}

/// アルファを持たない画像を作る。`pixels`のアルファは使わない。
pub fn opaque_graph(dx: &Dx, width: u32, pixels: &[Rgba]) -> Graph {
    load(dx, ColorData::XRGB8, width, pixels)
}

/// 裏画面の全体を`color`で塗る。
pub fn clear(dx: &Dx, [r, g, b, a]: Rgba) {
    dx.set_background_color(r, g, b, a);
    dx.clear_draw_screen().unwrap();
}

pub fn screen(dx: &Dx) -> Image {
    read_back_screen(dx).unwrap()
}
