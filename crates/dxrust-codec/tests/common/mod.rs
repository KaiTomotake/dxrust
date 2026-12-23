//! 結合試験の共通処理。

#![allow(dead_code, reason = "試験の実行ファイルごとに、使う関数が異なるため")]

use dxrust_codec::image::{
    GraphImage,
    ImageFileError,
    LoadImageOptions,
    create_graph_image,
    image_size,
};
use dxrust_core::{BaseImage, TextureImage};

/// 値を、リトルエンディアンのバイト列にする。
pub fn dwords(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

pub fn load(data: &[u8]) -> Result<GraphImage, ImageFileError> {
    create_graph_image(data, &LoadImageOptions::default(), &[])
}

/// 読み込んだイメージを返す。大きさだけを調べた結果が一致することも確かめる。
#[track_caller]
pub fn base_image(data: &[u8]) -> BaseImage {
    let GraphImage::BaseImage(image) = load(data).unwrap() else {
        panic!("BaseImageではありません");
    };
    assert_eq!(
        image_size(data, &[]).unwrap(),
        (image.width(), image.height())
    );
    image
}

/// 読み込んだイメージを返す。大きさだけを調べた結果が一致することも確かめる。
#[track_caller]
pub fn texture_image(data: &[u8]) -> TextureImage {
    let GraphImage::TextureImage(image) = load(data).unwrap() else {
        panic!("TextureImageではありません");
    };
    assert_eq!(
        image_size(data, &[]).unwrap(),
        (image.width(), image.height())
    );
    image
}

/// 全ての画素を、左上から順に`0xAARRGGBB`の値で返す。
pub fn argb_pixels(image: &BaseImage) -> Vec<u32> {
    let rect = image.rect();
    (0..rect.bottom)
        .flat_map(|y| (0..rect.right).map(move |x| (x, y)))
        .map(|(x, y)| image.get_pixel(x, y).unwrap().to_argb())
        .collect()
}

/// `required`バイト目までのどこで切っても`Truncated`になり、`required`バイトあれば読めることを確かめる。
///
/// `header`バイト未満では、形式を判定できない。
#[track_caller]
pub fn assert_truncated(data: &[u8], header: usize, required: usize) {
    for len in 0..required {
        let error = load(&data[..len]).unwrap_err();
        let expected = if len < header {
            matches!(error, ImageFileError::UnknownFormat)
        } else {
            matches!(error, ImageFileError::Truncated { .. })
        };
        assert!(expected, "{len}バイト: {error:?}");
    }
    load(&data[..required]).unwrap();
}

#[track_caller]
pub fn assert_invalid_size(data: &[u8]) {
    for error in [load(data).unwrap_err(), image_size(data, &[]).unwrap_err()] {
        let expected = matches!(
            error,
            ImageFileError::Image(dxrust_core::ImageError::InvalidSize { .. })
        );
        assert!(expected, "{error:?}");
    }
}

#[track_caller]
pub fn assert_unsupported(data: &[u8]) {
    let error = load(data).unwrap_err();
    assert!(
        matches!(error, ImageFileError::Unsupported { .. }),
        "{error:?}"
    );
}

#[track_caller]
pub fn assert_invalid_data(data: &[u8]) {
    let error = load(data).unwrap_err();
    assert!(
        matches!(error, ImageFileError::InvalidData { .. }),
        "{error:?}"
    );
}

/// 1バイトずつ値を変えても、読み込みがpanicせず、成功すればイメージの大きさが正しいことを確かめる。
pub fn assert_no_panic(data: &[u8]) {
    let mut data = data.to_vec();
    for index in 0..data.len() {
        let original = data[index];
        for value in [0, 1, 2, 0x7f, 0x80, 0xff, original ^ 1, original ^ 0x80] {
            data[index] = value;
            let size = image_size(&data, &[]);
            if let Ok((width, height)) = size
                && u64::from(width) * u64::from(height) > 1 << 20
            {
                // 巨大な画像のメモリの確保を繰り返すと、時間がかかりすぎる。
                continue;
            }
            if let Ok(image) = load(&data) {
                assert_eq!(size.unwrap(), (image.width(), image.height()));
            }
        }
        data[index] = original;
    }
}
