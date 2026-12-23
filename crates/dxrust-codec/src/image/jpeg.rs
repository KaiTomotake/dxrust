//! JPEG形式です。

use dxrust_core::{BaseImage, ColorData, ImageData, ImageError, Palette};
use jpeg_encoder::{ChromaSubsamplingMethod, ColorType, Encoder, SamplingFactor};
use zune_jpeg::{
    JpegDecoder,
    errors::DecodeErrors,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

use super::{GraphImage, ImageFileError, ImageSize, Reader, check_size, convert_tight, reserve};

const FORMAT: &str = "JPEG";
/// `SOI`マーカー。
pub(super) const SIGNATURE: &[u8] = &[0xff, 0xd8];

const fn unsupported(reason: &'static str) -> ImageFileError {
    ImageFileError::Unsupported {
        format: FORMAT,
        reason,
    }
}

/// `data`を読めなかった原因。
fn decode_error(data: &[u8], error: DecodeErrors) -> ImageFileError {
    if error.is_recoverable_eof() {
        return ImageFileError::Truncated { format: FORMAT };
    }
    if let DecodeErrors::Unsupported(_) = error {
        return unsupported("符号化の方式");
    }
    // `zune-jpeg`は、対応していない機能と、壊れたデータを区別しないことがある。
    unsupported_reason(data).map_or(
        ImageFileError::InvalidData {
            format: FORMAT,
            reason: "マーカーか圧縮したデータが壊れています",
        },
        unsupported,
    )
}

/// 仕様では正しいが、`zune-jpeg`が対応していない機能を使っていれば、その説明を返す。
fn unsupported_reason(data: &[u8]) -> Option<&'static str> {
    let mut reader = Reader::new(FORMAT, data.strip_prefix(SIGNATURE)?);
    loop {
        let (marker, segment) = next_segment(&mut reader).ok()??;
        return match (marker, segment) {
            // DHT、JPG、DAC
            (0xc4 | 0xc8 | 0xcc, _) => continue,
            // ベースライン、拡張、段階的な方式
            (0xc0..=0xc2, [depth, _, _, _, _, _, components @ ..]) => {
                if *depth != 8 {
                    Some("成分のビット数")
                } else if is_unsupported_sampling(components) {
                    Some("成分の間引き方")
                } else {
                    None
                }
            }
            (0xc3..=0xcf, _) => Some("符号化の方式"),
            _ => continue,
        };
    }
}

/// フレームのヘッダーの成分の一覧が、仕様では正しいが、`zune-jpeg`が対応していない間引き方か。
///
/// 横の比率が3の成分があるときと、3以上の比率に加えて、ほかの成分の比率も1でないときに読めない。
fn is_unsupported_sampling(components: &[u8]) -> bool {
    let ratios = || {
        let components = components.as_chunks().0.iter();
        components.map(|[_, ratio, _]| (ratio >> 4, ratio & 15))
    };
    let valid = ratios().all(|(x, y)| (1..=4).contains(&x) && (1..=4).contains(&y));
    let large = ratios().any(|(x, y)| x.max(y) >= 3);
    let sampled = ratios().filter(|ratio| *ratio != (1, 1)).count();
    valid && (ratios().any(|(x, _)| x == 3) || large && sampled > 1)
}

type Decoder<'a> = JpegDecoder<ZCursor<&'a [u8]>>;

/// ヘッダーを読み、大きさと、色の成分の数を返す。
fn open(data: &[u8]) -> Result<(Decoder<'_>, ImageSize, u8), ImageFileError> {
    let options = DecoderOptions::default()
        .set_max_width(u16::MAX.into())
        .set_max_height(u16::MAX.into());
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data), options);
    // データが途中で終わったときに、残りを灰色で埋めずに`Error`を返させる。
    decoder.set_incremental_mode(true);
    decoder
        .decode_headers()
        .map_err(|error| decode_error(data, error))?;
    let info = decoder.info().ok_or(unsupported("ヘッダーの内容"))?;
    let (width, height) = (info.width.into(), info.height.into());
    if height == 0 {
        return Err(unsupported("画素の後にある高さの指定"));
    }
    check_size(width, height)?;
    if info.pixel_density != 8 {
        return Err(unsupported("成分のビット数"));
    }
    if ![1, 3, 4].contains(&info.components) {
        return Err(unsupported("成分の数"));
    }
    Ok((decoder, (width, height), info.components))
}

/// `color_space`に変換した画素を、余白なしで返す。`data`は、`decoder`が読んでいる内容。
fn decode(
    data: &[u8],
    mut decoder: Decoder<'_>,
    (width, height): ImageSize,
    color_space: ColorSpace,
) -> Result<Vec<u8>, ImageFileError> {
    decoder.set_options(decoder.options().jpeg_set_out_colorspace(color_space));
    let too_large = ImageError::InvalidSize { width, height };
    let len = decoder.output_buffer_size().ok_or(too_large)?;
    let mut pixels = Vec::new();
    reserve(&mut pixels, len)?;
    pixels.resize(len, 0);
    decoder
        .decode_into(&mut pixels)
        .map_err(|error| decode_error(data, error))?;
    Ok(pixels)
}

pub(super) fn size(data: &[u8]) -> Result<ImageSize, ImageFileError> {
    Ok(open(data)?.1)
}

pub(super) fn load(data: &[u8]) -> Result<GraphImage, ImageFileError> {
    let (decoder, (width, height), components) = open(data)?;
    let (color_space, color_data) = if components == 1 {
        (ColorSpace::Luma, ColorData::PAL8)
    } else {
        (ColorSpace::RGB, ColorData::RGB8)
    };
    let mut pixels = decode(data, decoder, (width, height), color_space)?;
    if components != 1 {
        // `RGB8`は、メモリ上では青、緑、赤の順に並ぶ。
        for [r, _, b] in pixels.as_chunks_mut().0 {
            std::mem::swap(r, b);
        }
    }
    let pitch = width as usize * color_data.pixel_byte();
    let mut image = BaseImage::from_raw(width, height, color_data, pitch, pixels)?;
    if let Some(palette) = image.palette_mut() {
        *palette = Palette::gray();
    }
    Ok(image.into())
}

/// TIFFの中のJPEGを展開し、画素を返す。
///
/// 色の表し方はTIFFのタグが決めるため、間引いた色差を補間するだけで、成分の値を変換しない。
/// 大きさと成分の数を`is_expected`に渡し、`false`なら、展開せずに`Error`を返す。
pub(super) fn decode_raw(
    data: &[u8],
    is_expected: impl FnOnce(ImageSize, usize) -> bool,
) -> Result<Vec<u8>, ImageFileError> {
    let (decoder, size, components) = open(data)?;
    if !is_expected(size, components.into()) {
        return Err(ImageFileError::InvalidData {
            format: FORMAT,
            reason: "大きさか成分の数が不正です",
        });
    }
    let color_space = decoder.input_colorspace();
    decode(
        data,
        decoder,
        size,
        color_space.ok_or(unsupported("色の表し方"))?,
    )
}

/// JPEGファイルの内容から、Exif情報を取り出します。
///
/// 先頭の`Exif\0\0`の6バイトを含む、`APP1`マーカーの内容をそのまま返します。その後ろがTIFF形式のデータです。
/// 画素のデータより前にExif情報がなければ`None`を返します。
///
/// # Errors
///
/// - JPEGファイルでないとき: [`ImageFileError::UnknownFormat`]
/// - Exif情報か画素のデータが見つかる前に終わっているとき: [`ImageFileError::Truncated`]
/// - マーカーの長さが不正なとき: [`ImageFileError::InvalidData`]
pub fn exif(data: &[u8]) -> Result<Option<&[u8]>, ImageFileError> {
    let data = data
        .strip_prefix(SIGNATURE)
        .ok_or(ImageFileError::UnknownFormat)?;
    let mut reader = Reader::new(FORMAT, data);
    while let Some((marker, segment)) = next_segment(&mut reader)? {
        if marker == 0xe1 && segment.starts_with(b"Exif\0\0") {
            return Ok(Some(segment));
        }
    }
    Ok(None)
}

/// 次のマーカーと、その内容。長さのないマーカーは読み飛ばし、画素のデータか終わりに達すれば`None`を返す。
fn next_segment<'a>(reader: &mut Reader<'a>) -> Result<Option<(u8, &'a [u8])>, ImageFileError> {
    loop {
        // マーカーの前の余分なバイトと、0xffの繰り返しを読み飛ばす。
        while reader.u8()? != 0xff {}
        let marker = loop {
            match reader.u8()? {
                0xff => {}
                marker => break marker,
            }
        };
        match marker {
            // 0xffの後の0はマーカーではない。TEMとRSTには長さがない。
            0x00 | 0x01 | 0xd0..=0xd7 => {}
            // EOIかSOS
            0xd9 | 0xda => return Ok(None),
            _ => {
                let len = usize::from(reader.u16()?.swap_bytes());
                let len = len.checked_sub(2).ok_or(ImageFileError::InvalidData {
                    format: FORMAT,
                    reason: "マーカーの長さが2未満です",
                })?;
                return Ok(Some((marker, reader.take(len)?)));
            }
        }
    }
}

/// JPEGで保存するときの、色差の成分の間引き方です。
///
/// 間引くとファイルが小さくなりますが、色の境目がぼやけます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum JpegSampling {
    /// 間引きません。4:4:4に当たります。
    Sample1x1,
    /// 横に並ぶ2画素で共有します。4:2:2に当たります。
    Sample2x1,
    /// 縦横に並ぶ4画素で共有します。4:2:0に当たります。DxLibは、常にこの方式で保存します。
    #[default]
    Sample2x2,
}

/// イメージをJPEGファイルの内容に変換します。
///
/// アルファは保存しません。`quality`は画質で、大きいほど元の画像に近く、ファイルも大きくなります。
/// 0は1、100より大きい値は100とみなします。
/// 幅か高さが65500を超えるファイルは、DxLibなどのlibjpegを使うソフトウェアでは読めません。
///
/// # Errors
///
/// - 幅か高さが65535を超えるとき: [`ImageFileError::Unsupported`]
/// - メモリが足りないとき: [`ImageError::OutOfMemory`]
pub fn encode<D: ImageData>(
    image: &BaseImage<D>,
    quality: u8,
    sampling: JpegSampling,
) -> Result<Vec<u8>, ImageFileError> {
    let too_large = unsupported("65535を超える幅か高さ");
    let (Ok(width), Ok(height)) = (image.width().try_into(), image.height().try_into()) else {
        return Err(too_large);
    };
    let pixels = convert_tight(image, ColorData::RGB8)?;
    let mut file = Vec::new();
    let mut encoder = Encoder::new(&mut file, quality.clamp(1, 100));
    encoder.set_sampling_factor(match sampling {
        JpegSampling::Sample1x1 => SamplingFactor::R_4_4_4,
        JpegSampling::Sample2x1 => SamplingFactor::R_4_2_2,
        JpegSampling::Sample2x2 => SamplingFactor::R_4_2_0,
    });
    encoder.set_chroma_subsampling_method(ChromaSubsamplingMethod::Average);
    // メモリへの書き込みは失敗せず、大きさは確かめてある。
    encoder
        .encode(&pixels, width, height, ColorType::Bgr)
        .map_err(|_| too_large)?;
    Ok(file)
}
