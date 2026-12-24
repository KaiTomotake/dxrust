//! 結合試験の共通処理。

#![allow(dead_code, reason = "試験の実行ファイルごとに、使う関数が異なるため")]

pub mod ogg;
pub mod random_theora;
pub mod random_vorbis;
pub mod theora;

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

/// 圧縮していないブロックだけを使う、zlib形式のデータ(RFC 1950と1951)。
pub fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut stream = vec![0x78, 0x01];
    let blocks = data.chunks(0xffff).collect::<Vec<_>>();
    for (index, block) in blocks.iter().enumerate() {
        let len = block.len() as u16;
        stream.push(u8::from(index + 1 == blocks.len()));
        stream.extend(len.to_le_bytes());
        stream.extend((!len).to_le_bytes());
        stream.extend(*block);
    }
    let (mut a, mut b) = (1, 0);
    for byte in data {
        a = (a + u32::from(*byte)) % 65521;
        b = (b + a) % 65521;
    }
    stream.extend((b << 16 | a).to_be_bytes());
    stream
}

/// 上位のビットから順に詰める。
#[derive(Default)]
pub struct BitWriter {
    pub bytes: Vec<u8>,
    used: u32,
}

impl BitWriter {
    pub fn put(&mut self, value: u32, bits: u32) {
        for bit in (0..bits).rev() {
            if self.used.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let byte = self.bytes.last_mut().unwrap();
            *byte |= ((value >> bit & 1) as u8) << (7 - self.used % 8);
            self.used += 1;
        }
    }

    /// `0`と`1`の並びを追加する。空白は無視する。
    pub fn put_str(&mut self, bits: &str) {
        for bit in bits.chars().filter(|bit| *bit != ' ') {
            self.put(bit.to_digit(2).unwrap(), 1);
        }
    }
}

/// JPEGのマーカーと内容。長さは内容から求める。
pub fn jpeg_segment(marker: u8, data: &[u8]) -> Vec<u8> {
    let mut segment = vec![0xff, marker];
    segment.extend((data.len() as u16 + 2).to_be_bytes());
    segment.extend(data);
    segment
}

/// 量子化の値がすべて8の表と、短いハフマン表。直流成分の1は、画素の値の1に当たる。
///
/// 直流は、分類の番号をそのまま4ビットの符号にする。交流は`0`が`EOB`で、`10`が、
/// 0を飛ばさずに5ビットの値が続くことを表す。
pub fn jpeg_tables() -> Vec<u8> {
    let mut quantization = vec![0];
    quantization.extend([8; 64]);
    let mut dc = vec![0x00, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    dc.extend(0..9);
    let ac = [
        0x10, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x00, 0x05,
    ];
    [
        jpeg_segment(0xdb, &quantization),
        jpeg_segment(0xc4, &dc),
        jpeg_segment(0xc4, &ac),
    ]
    .concat()
}

impl BitWriter {
    /// JPEGの直流成分の差分。
    pub fn put_jpeg_dc(&mut self, difference: i32) {
        let bits = 32 - difference.unsigned_abs().leading_zeros();
        self.put(bits, 4);
        // 負の値は、1の補数で表す。
        self.put((difference - i32::from(difference < 0)) as u32, bits);
    }

    /// 余りを1で埋め、`0xff`の後に0を入れたJPEGのデータにする。
    pub fn finish_jpeg(mut self) -> Vec<u8> {
        while !self.used.is_multiple_of(8) {
            self.put(1, 1);
        }
        let stuff = |byte| {
            if byte == 0xff {
                vec![0xff, 0]
            } else {
                vec![byte]
            }
        };
        self.bytes.into_iter().flat_map(stuff).collect()
    }
}

/// 全ての表が共通の、ベースライン方式の`SOF0`と`SOS`とデータ。`sampling`は、成分ごとの横と縦の比率。
pub fn jpeg_scan(width: u16, height: u16, sampling: &[(u8, u8)], data: Vec<u8>) -> Vec<u8> {
    let mut frame = vec![8];
    frame.extend(height.to_be_bytes());
    frame.extend(width.to_be_bytes());
    frame.push(sampling.len() as u8);
    let mut scan = vec![sampling.len() as u8];
    for (id, (horizontal, vertical)) in (1..).zip(sampling) {
        frame.extend([id, horizontal << 4 | vertical, 0]);
        scan.extend([id, 0]);
    }
    scan.extend([0, 63, 0]);
    [
        jpeg_segment(0xc0, &frame),
        jpeg_segment(0xda, &scan),
        data,
        vec![0xff, 0xd9],
    ]
    .concat()
}
