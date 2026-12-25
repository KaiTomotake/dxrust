//! GDIのビットマップと、`BITMAPINFO`で表す画素のデータ。

use std::path::Path;

use dxrust_codec::image::bmp::{BitmapInfo, BmpHeader};
use dxrust_core::{
    BaseImage,
    ColorData,
    ColorMatchBltOptions,
    ColorU8,
    Error as CoreError,
    ImageData,
    ImageError,
    PackedFormat,
    ShavedMode,
};
use windows::Win32::{
    Foundation::{E_FAIL, E_POINTER},
    Graphics::Gdi::{
        BI_BITFIELDS,
        BI_COMPRESSION,
        BI_RGB,
        BITMAP,
        BITMAPINFO,
        BITMAPINFOHEADER,
        CreateCompatibleDC,
        CreateDIBSection,
        DIB_RGB_COLORS,
        DeleteDC,
        DeleteObject,
        GetDIBits,
        GetObjectW,
        HBITMAP,
        RGBQUAD,
    },
};

use crate::{Dx, Error, LoadImageOptions, OsError, error::OsResultExt as _};

const HEADER_SIZE: u32 = size_of::<BITMAPINFOHEADER>() as u32;

/// 256色のパレットを置ける`BITMAPINFO`です。メモリ上の並びは`BITMAPINFO`と同じです。
///
/// 画素のデータは含みません。
#[doc(alias = "BITMAPINFO")]
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct BmpInfo {
    /// `bmiHeader`に当たる、大きさと形式。
    pub header: BITMAPINFOHEADER,
    /// `bmiColors`に当たるパレット。`biCompression`が`BI_BITFIELDS`なら、先頭の3つが赤、緑、青のマスクです。
    pub colors: [RGBQUAD; 256],
}

impl BmpInfo {
    /// Win32の関数に渡すポインターを返します。
    pub const fn as_ptr(&self) -> *const BITMAPINFO {
        std::ptr::from_ref(self).cast()
    }

    /// 上の行から順に並べた、圧縮しない画素のデータの情報を作る。
    fn new(image: &BaseImage<impl ImageData>, bit_count: u16, compression: BI_COMPRESSION) -> Self {
        // 幅と高さは、`BaseImage`によって`i32`に収まる。
        let header = BITMAPINFOHEADER {
            biSize: HEADER_SIZE,
            biWidth: image.width() as i32,
            biHeight: -(image.height() as i32),
            biPlanes: 1,
            biBitCount: bit_count,
            biCompression: compression.0,
            ..Default::default()
        };
        let mut colors = [RGBQUAD::default(); 256];
        if let Some(palette) = image.palette() {
            for (dest, color) in colors.iter_mut().zip(palette.colors()) {
                *dest = RGBQUAD {
                    rgbBlue: color.b,
                    rgbGreen: color.g,
                    rgbRed: color.r,
                    rgbReserved: 0,
                };
            }
        }
        Self { header, colors }
    }
}

fn to_argb(color: RGBQUAD) -> u32 {
    u32::from_le_bytes([
        color.rgbBlue,
        color.rgbGreen,
        color.rgbRed,
        color.rgbReserved,
    ])
}

fn from_argb(value: u32) -> RGBQUAD {
    let [blue, green, red, reserved] = value.to_le_bytes();
    RGBQUAD {
        rgbBlue: blue,
        rgbGreen: green,
        rgbRed: red,
        rgbReserved: reserved,
    }
}

/// `BITMAPINFO`で表す画素のデータから、イメージを作ります。`ConvBitmapToGraphImage`に当たります。
///
/// 無圧縮、`BI_BITFIELDS`、`BI_RLE8`、`BI_RLE4`に対応します。
/// パレットを使う形式は[`ColorData::PAL8`]、`BI_RGB`の32ビットの形式は[`ColorData::XRGB8`]になります。
///
/// # Errors
///
/// - `biSize`が`BITMAPINFOHEADER`の大きさと違うとき: [`CoreError::InvalidArgument`]
/// - 大きさや形式が不正か、データが足りないとき: その原因を表す[`ImageFileError`](crate::ImageFileError)
#[doc(alias = "ConvBitmapToGraphImage")]
pub fn conv_bitmap_to_graph_image(
    bmp_info: &BmpInfo,
    graph_data: &[u8],
) -> Result<BaseImage, Error> {
    let BmpInfo { header, colors } = bmp_info;
    if header.biSize != HEADER_SIZE {
        let reason = "biSizeをBITMAPINFOHEADERの大きさにしてください";
        return Err(CoreError::invalid_argument("bmp_info", reason).into());
    }
    let count = match header.biClrUsed {
        0 => colors.len(),
        count => colors.len().min(count as usize),
    };
    let palette = colors.map(|color| ColorU8::from_argb(to_argb(color)));
    let header = BmpHeader::new(&BitmapInfo {
        width: header.biWidth,
        height: header.biHeight,
        bit_count: header.biBitCount,
        compression: header.biCompression,
        masks: [
            to_argb(colors[0]),
            to_argb(colors[1]),
            to_argb(colors[2]),
            0,
        ],
        colors: &palette[..count],
        rgb32: PackedFormat::XRGB8,
    })?;
    Ok(header.decode(graph_data)?)
}

/// イメージを、`BITMAPINFO`と画素のデータに変換します。`ConvGraphImageToBitmap`に当たります。
///
/// パレットを持つ形式で`full_color_conv`が`false`なら8ビット、ほかは24ビットになります。アルファは失われます。
/// 画素のデータは、上の行から順に並びます。1行のバイト数は4の倍数です。
///
/// # Errors
///
/// メモリが足りないとき、[`ImageError::OutOfMemory`]を返します。
#[doc(alias = "ConvGraphImageToBitmap")]
#[doc(alias = "CreateBmpInfo")]
pub fn conv_graph_image_to_bitmap<D: ImageData>(
    image: &BaseImage<D>,
    full_color_conv: bool,
) -> Result<(BmpInfo, Vec<u8>), Error> {
    let use_palette = image.palette().is_some() && !full_color_conv;
    let (color_data, bit_count) = if use_palette {
        (ColorData::PAL8, 8)
    } else {
        (ColorData::RGB8, 24)
    };
    let converted = convert(image, color_data, ShavedMode::None)?;
    let info = BmpInfo::new(&converted, bit_count, BI_RGB);
    Ok((info, converted.into_data()))
}

/// 指定した形式の、1行のバイト数が4の倍数のイメージを作る。パレットは、元のものを引き継ぐ。
fn convert<D: ImageData>(
    image: &BaseImage<D>,
    color_data: ColorData,
    shaved_mode: ShavedMode,
) -> Result<BaseImage, ImageError> {
    let mut converted = BaseImage::new(image.width(), image.height(), color_data)?;
    if let (Some(dest), Some(src)) = (converted.palette_mut(), image.palette()) {
        dest.clone_from(src);
    }
    let options = ColorMatchBltOptions {
        shaved_mode,
        ..Default::default()
    };
    image.color_match_blt(image.rect(), &mut converted, 0, 0, &options)?;
    Ok(converted)
}

/// 1行のビット数と全体のバイト数が、GDIで扱える32ビットに収まるか。
fn fits_dib(width: u32, height: u32, bit_count: u16) -> bool {
    let fits = |value| u32::try_from(value).is_ok();
    let row_bits = (u64::from(width) * u64::from(bit_count)).next_multiple_of(32);
    let bytes = (row_bits / 8).checked_mul(height.into());
    fits(row_bits) && bytes.is_some_and(fits)
}

/// GDIの関数のエラー。失敗しても、原因が設定されないことがある。
fn dib_error(error: OsError) -> Error {
    Error::Dib(match error.code() {
        0 => OsError::new(error.operation(), E_FAIL),
        _ => error,
    })
}

/// [`DibGraph`]を作るときの設定です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DibGraphOptions {
    /// 画素の形式。`None`なら、パレットを持つイメージは8ビット、ほかは24ビットにします。
    pub color_data: Option<ColorData>,
    /// 16ビットの形式などで、画質の劣化を抑える方法。
    pub shaved_mode: ShavedMode,
}

/// GDIのビットマップです。`CreateDIBGraph`が返す`HBITMAP`に当たり、破棄すると`DeleteObject`で解放します。
///
/// [`Dx`]とは独立していて、[`Dx`]の終了後も使えます。
///
/// ```no_run
/// # fn example() -> Result<(), dxrust::Error> {
/// use dxrust::{BaseImage, ColorData, DibGraph, DibGraphOptions, get_color};
///
/// let mut image = BaseImage::new(16, 16, ColorData::ARGB8)?;
/// image.fill(get_color(255, 128, 0));
/// let bitmap = DibGraph::new(&image, &DibGraphOptions::default())?;
/// // Win32の関数に`bitmap.handle()`を渡す。
/// # Ok(())
/// # }
/// ```
#[doc(alias = "HBITMAP")]
#[derive(Debug, PartialEq, Eq)]
pub struct DibGraph(HBITMAP);

impl DibGraph {
    /// ビットマップの所有権を受け取る。
    ///
    /// # Safety
    ///
    /// `bitmap`は有効なDIBセクションで、ほかに解放するものがあってはならない。
    pub(crate) unsafe fn from_handle(bitmap: HBITMAP) -> Self {
        Self(bitmap)
    }

    /// イメージからビットマップを作ります。
    ///
    /// 作るのは、上の行から順に並んだDIBセクションです。[`ColorData::ARGB8`]を指定すると、アルファも書き込みます。
    ///
    /// # Errors
    ///
    /// - `color_data`が、[`ColorData::RGB8`]以外の24ビットの形式か、[`ColorData::Channels`]のとき:
    ///   [`ImageError::UnsupportedFormat`]
    /// - パレットを持たないイメージで、`color_data`がパレットを使う形式のとき: [`ImageError::UnsupportedFormat`]
    /// - 画素のデータが4GiB以上か、1行が512MiB以上になるとき: [`ImageError::InvalidSize`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - ビットマップを作れないとき: [`Error::Dib`]
    #[doc(alias = "CreateDIBGraphToMem")]
    pub fn new<D: ImageData>(
        image: &BaseImage<D>,
        options: &DibGraphOptions,
    ) -> Result<Self, Error> {
        let default = match image.color_data() {
            ColorData::Palette8 { .. } => ColorData::PAL8,
            _ => ColorData::RGB8,
        };
        let color_data = options.color_data.unwrap_or(default);
        let (bit_count, compression) = match color_data {
            ColorData::Palette8 { .. } if image.palette().is_some() => (8, BI_RGB),
            ColorData::Packed(PackedFormat::RGB8) => (24, BI_RGB),
            ColorData::Packed(PackedFormat::ARGB8 | PackedFormat::XRGB8) => (32, BI_RGB),
            ColorData::Packed(format) if format.color_bit_depth() != 24 => {
                (format.color_bit_depth().into(), BI_BITFIELDS)
            }
            _ => return Err(ImageError::UnsupportedFormat.into()),
        };
        let (width, height) = (image.width(), image.height());
        if !fits_dib(width, height, bit_count) {
            return Err(ImageError::InvalidSize { width, height }.into());
        }
        let converted = convert(image, color_data, options.shaved_mode)?;
        let mut info = BmpInfo::new(&converted, bit_count, compression);
        if let ColorData::Packed(format) = color_data
            && compression == BI_BITFIELDS
        {
            info.colors[0] = from_argb(format.red_mask());
            info.colors[1] = from_argb(format.green_mask());
            info.colors[2] = from_argb(format.blue_mask());
        }

        let mut bits = std::ptr::null_mut();
        // SAFETY: `info`は、形式に必要なパレットかマスクを含む有効な`BITMAPINFO`で、`bits`は書き込み可能である。
        // `DIB_RGB_COLORS`ではデバイスコンテキストを使わないため、`None`でよい。
        let bitmap =
            unsafe { CreateDIBSection(None, info.as_ptr(), DIB_RGB_COLORS, &mut bits, None, 0) }
                .os("CreateDIBSection")
                .map_err(dib_error)?;
        let graph = Self(bitmap);
        if bits.is_null() {
            return Err(Error::Dib(OsError::new("CreateDIBSection", E_POINTER)));
        }
        let data = converted.data();
        // SAFETY: DIBセクションの画素の領域は、`info`の高さと、4の倍数に切り上げた1行のバイト数の積の大きさを持つ。
        // 1行のビット数と全体のバイト数が、GDIの32ビットの計算であふれないことは、`fits_dib`で確かめた。
        // `converted`は同じ大きさと形式で、`BaseImage::new`が1行のバイト数を4の倍数にするため、長さが等しい。
        // 作ったばかりの領域なので、`data`と重ならず、GDIの描画も残っていない。
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), bits.cast(), data.len()) };
        Ok(graph)
    }

    /// ビットマップの画素を読み込み、[`ColorData::XRGB8`]のイメージを作ります。GDIで描いた内容も読めます。
    ///
    /// ビットマップのアルファは読みません。ビットマップをデバイスコンテキストに選択しているときは、先に選択を外します。
    ///
    /// # Errors
    ///
    /// - ビットマップを読めないとき: [`Error::Dib`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    pub fn base_image(&self) -> Result<BaseImage, Error> {
        let mut bitmap = BITMAP::default();
        let size = size_of::<BITMAP>() as i32;
        // SAFETY: `bitmap`は、`size`バイトの書き込み可能な領域である。
        let written = unsafe {
            GetObjectW(
                self.0.into(),
                size,
                Some(std::ptr::from_mut(&mut bitmap).cast()),
            )
        };
        if written != size {
            return Err(dib_error(OsError::last("GetObjectW")));
        }
        // 幅と高さは、`new`で確かめたとおり、1以上である。
        let (width, height) = (bitmap.bmWidth as u32, bitmap.bmHeight as u32);
        let mut image = BaseImage::new(width, height, ColorData::XRGB8)?;
        let mut info = BmpInfo::new(&image, 32, BI_RGB);
        // SAFETY: デバイスコンテキストは、作れたことを確かめてから使い、1回だけ解放する。
        // `image`の画素は、`info`の大きさと形式の、余白のない行の並びと同じ大きさである。
        // `info`は、書き込み可能な、256色のパレットを置ける`BITMAPINFO`である。
        let result = unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err(dib_error(OsError::last("CreateCompatibleDC")));
            }
            let lines = GetDIBits(
                dc,
                self.0,
                0,
                height,
                Some(image.data_mut().as_mut_ptr().cast()),
                std::ptr::from_mut(&mut info).cast(),
                DIB_RGB_COLORS,
            );
            // 後の関数がエラーの値を変えるため、先に調べる。
            let result = if lines == bitmap.bmHeight {
                Ok(())
            } else {
                Err(OsError::last("GetDIBits"))
            };
            let _ = DeleteDC(dc);
            result
        };
        result.map_err(dib_error)?;
        Ok(image)
    }

    /// ビットマップのハンドルを返します。この値を破棄するまで有効です。`DeleteObject`に渡さないでください。
    pub fn handle(&self) -> HBITMAP {
        self.0
    }

    /// ビットマップの所有権を手放し、ハンドルを返します。使い終わったら`DeleteObject`で解放してください。
    pub fn into_handle(self) -> HBITMAP {
        std::mem::ManuallyDrop::new(self).0
    }
}

impl Drop for DibGraph {
    fn drop(&mut self) {
        // SAFETY: このビットマップを所有しており、ここで1回だけ解放する。
        // デバイスコンテキストに選択されている間は失敗するが、ここでできることはない。
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

impl Dx {
    /// 画像ファイルからGDIのビットマップを作ります。`CreateDIBGraph`に当たります。
    ///
    /// 読める形式は[`Dx::create_base_image_to_file`]と同じです。
    ///
    /// # Errors
    ///
    /// - 画像を読めないとき: [`Dx::create_base_image_to_file`]と同じエラー
    /// - ビットマップを作れないとき: [`DibGraph::new`]と同じエラー
    #[doc(alias = "CreateDIBGraph")]
    #[doc(alias = "CreateDIBGraphVer2")]
    pub fn create_dib_graph(
        &self,
        path: impl AsRef<Path>,
        load_options: &LoadImageOptions,
        options: &DibGraphOptions,
    ) -> Result<DibGraph, Error> {
        DibGraph::new(
            &self.create_base_image_to_file(path, load_options)?,
            options,
        )
    }

    /// メモリにある画像ファイルの内容から、GDIのビットマップを作ります。`CreateDIBGraphVer2`に当たります。
    ///
    /// # Errors
    ///
    /// ファイルの読み込みを除き、[`Dx::create_dib_graph`]と同じです。
    #[doc(alias = "CreateDIBGraphVer2")]
    pub fn create_dib_graph_to_mem(
        &self,
        file_image: &[u8],
        load_options: &LoadImageOptions,
        options: &DibGraphOptions,
    ) -> Result<DibGraph, Error> {
        DibGraph::new(
            &self.create_base_image_to_mem(file_image, load_options)?,
            options,
        )
    }

    /// 画像ファイルと、対になるアルファマスクのファイルから、GDIのビットマップを作ります。
    /// `CreateDIBGraph_plus_Alpha`に当たります。
    ///
    /// アルファマスクの名前と設定の適用は、[`Dx::create_graph_image_plus_alpha`]と同じです。
    /// ファイルがなければ、2つ目の値は`None`です。
    ///
    /// # Errors
    ///
    /// どちらかの画像を読めないか、ビットマップを作れないときに、[`Dx::create_dib_graph`]と同じエラーを返します。
    #[doc(alias = "CreateDIBGraph_plus_Alpha")]
    #[doc(alias = "CreateDIBGraphVer2_plus_Alpha")]
    pub fn create_dib_graph_plus_alpha(
        &self,
        path: impl AsRef<Path>,
        load_options: &LoadImageOptions,
        options: &DibGraphOptions,
    ) -> Result<(DibGraph, Option<DibGraph>), Error> {
        let path = path.as_ref();
        let graph = self.create_dib_graph(path, load_options, options)?;
        let mask = self
            .loader()
            .create_alpha_mask(path, load_options)?
            .map(|mask| DibGraph::new(&mask, options))
            .transpose()?;
        Ok((graph, mask))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gdiで扱える大きさを調べる() {
        // 1行は、4の倍数のバイト数に切り上げる。
        for (width, height, bit_count, expected) in [
            (1, 1, 8, true),
            (65535, 65535, 8, true),
            (65535, 65536, 8, false),
            (65532, 65536, 8, true),
            (32768, 32767, 32, true),
            (32768, 32768, 32, false),
            // 1行のビット数の上限。
            ((1 << 29) - 4, 1, 8, true),
            ((1 << 29) - 3, 1, 8, false),
            ((1 << 27) - 1, 1, 32, true),
            (1 << 27, 1, 32, false),
            (u32::MAX, u32::MAX, 32, false),
        ] {
            assert_eq!(
                fits_dib(width, height, bit_count),
                expected,
                "{width}×{height}、{bit_count}ビット"
            );
        }
    }
}
