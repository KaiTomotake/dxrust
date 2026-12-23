//! OSの画像コーデック(WIC)による読み込み。
//!
//! 組み込みの処理が対応していない形式と機能だけに使う。

use dxrust_codec::image::{GraphImage, ImageFileError, check_size};
use dxrust_core::{BaseImage, ColorData, ImageError};
use windows::Win32::{
    Foundation::WINCODEC_ERR_COMPONENTNOTFOUND,
    Graphics::Imaging::{
        CLSID_WICImagingFactory,
        GUID_WICPixelFormat24bppBGR,
        GUID_WICPixelFormat24bppRGB,
        GUID_WICPixelFormat32bppBGR,
        GUID_WICPixelFormat32bppBGRA,
        GUID_WICPixelFormat32bppRGB,
        IWICBitmapSource,
        IWICImagingFactory,
        WICConvertBitmapSource,
        WICDecodeMetadataCacheOnDemand,
    },
    System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
};

use crate::{
    Error,
    com::Com,
    error::{OsError, OsResultExt},
};

/// 組み込みの処理が`error`を返した画像の大きさを調べる。
pub(crate) fn image_size(
    com: &Com,
    data: &[u8],
    error: ImageFileError,
) -> Result<(u32, u32), Error> {
    with_frame(com, data, error, source_size)
}

/// 組み込みの処理が`error`を返した画像を読む。
pub(crate) fn load(com: &Com, data: &[u8], error: ImageFileError) -> Result<GraphImage, Error> {
    with_frame(com, data, error, read_source)
}

fn read_source(source: &IWICBitmapSource) -> Result<GraphImage, Error> {
    let (width, height) = source_size(source)?;
    // SAFETY: `com`によりCOMは初期化されていて、オブジェクトは有効。
    let format = unsafe { source.GetPixelFormat() }
        .os("IWICBitmapSource::GetPixelFormat")
        .map_err(Error::Wic)?;
    // アルファのない形式は、`ARGB8`にせずに読む。
    #[expect(
        non_upper_case_globals,
        reason = "定数の名前は`windows`クレートに従うため"
    )]
    let (wic_format, color_data) = match format {
        GUID_WICPixelFormat24bppBGR | GUID_WICPixelFormat24bppRGB => {
            (GUID_WICPixelFormat24bppBGR, ColorData::RGB8)
        }
        GUID_WICPixelFormat32bppBGR | GUID_WICPixelFormat32bppRGB => {
            (GUID_WICPixelFormat32bppBGR, ColorData::XRGB8)
        }
        _ => (GUID_WICPixelFormat32bppBGRA, ColorData::ARGB8),
    };
    // SAFETY: 変換先の形式は定数への参照で、呼び出しの間は有効。
    let converted = unsafe { WICConvertBitmapSource(&wic_format, source) }
        .os("WICConvertBitmapSource")
        .map_err(Error::Wic)?;

    let too_large = ImageError::InvalidSize { width, height };
    let pitch = width as usize * color_data.pixel_byte();
    let bytes = pitch.checked_mul(height as usize);
    let (Some(bytes), Ok(stride)) = (bytes, pitch.try_into()) else {
        return Err(too_large.into());
    };
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(bytes)
        .map_err(|_| ImageError::OutOfMemory { bytes })?;
    pixels.resize(bytes, 0);
    // SAFETY: 範囲をnullにすると全体を表す。バッファーは、全ての行を収める長さがある。
    // `check_size`により長さは2の30乗以下なので、`windows`クレートの中の`u32`への変換も失敗しない。
    unsafe { converted.CopyPixels(std::ptr::null(), stride, &mut pixels) }
        .os("IWICBitmapSource::CopyPixels")
        .map_err(Error::Wic)?;
    Ok(BaseImage::from_raw(width, height, color_data, pitch, pixels)?.into())
}

fn source_size(source: &IWICBitmapSource) -> Result<(u32, u32), Error> {
    let (mut width, mut height) = (0, 0);
    // SAFETY: 書き込み先は有効なローカル変数。
    unsafe { source.GetSize(&mut width, &mut height) }
        .os("IWICBitmapSource::GetSize")
        .map_err(Error::Wic)?;
    check_size(width, height)?;
    Ok((width, height))
}

/// 最初のフレームを開いて、`read`を呼ぶ。
///
/// 対応するコーデックがなければ、組み込みの処理の`error`を返す。
fn with_frame<T>(
    _com: &Com,
    data: &[u8],
    error: ImageFileError,
    read: impl FnOnce(&IWICBitmapSource) -> Result<T, Error>,
) -> Result<T, Error> {
    // `InitializeFromMemory`は、空のデータと、長さが`u32`を超えるデータを扱えない。
    if data.is_empty() || u32::try_from(data.len()).is_err() {
        return Err(error.into());
    }
    let open = || -> Result<_, OsError> {
        // SAFETY: `_com`によりCOMは初期化されている。`stream`は`data`を複製せずに参照するが、`stream`と、
        // それを使うデコーダーとフレームは、`data`の借用が続く`with_frame`の中で破棄する。`read`はフレームを
        // 借りるだけで、その結果にCOMオブジェクトを含めない。
        unsafe {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                    .os("CoCreateInstance")?;
            let stream = factory
                .CreateStream()
                .os("IWICImagingFactory::CreateStream")?;
            stream
                .InitializeFromMemory(data)
                .os("IWICStream::InitializeFromMemory")?;
            let vendor = std::ptr::null();
            factory
                .CreateDecoderFromStream(&stream, vendor, WICDecodeMetadataCacheOnDemand)
                .os("IWICImagingFactory::CreateDecoderFromStream")?
                .GetFrame(0)
                .os("IWICBitmapDecoder::GetFrame")
        }
    };
    let result = open().map_err(Error::Wic).and_then(|frame| read(&frame));
    match result {
        // 組み込みの処理が形式を知っていれば、そのエラーの方が原因を詳しく表す。
        Err(Error::Wic(os_error))
            if error != ImageFileError::UnknownFormat
                || os_error.code() == WINCODEC_ERR_COMPONENTNOTFOUND.0 =>
        {
            Err(error.into())
        }
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use windows::{
        Win32::Graphics::Imaging::{
            GUID_WICPixelFormat1bppIndexed,
            GUID_WICPixelFormat8bppGray,
            GUID_WICPixelFormat32bppPBGRA,
            GUID_WICPixelFormat32bppRGBA,
            WICBitmapCacheOnDemand,
        },
        core::GUID,
    };

    use super::*;

    fn factory() -> IWICImagingFactory {
        // SAFETY: 呼び出し元がCOMを初期化している。
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.unwrap()
    }

    #[test]
    fn 画素の形式を変換する() {
        let _com = Com::initialize().unwrap();
        // 2×2の画像。行の間に、`99`の余白がある。
        let rgb = [1, 2, 3, 4, 5, 6, 99, 99, 7, 8, 9, 10, 11, 12, 99, 99];
        let rgba = [
            10, 20, 30, 128, 1, 2, 3, 0, 99, 99, 99, 99, 4, 5, 6, 255, 7, 8, 9, 64, 99, 99, 99, 99,
        ];
        let premultiplied = [51, 17, 0, 51, 0, 0, 0, 0, 1, 2, 3, 255, 0, 0, 85, 85];
        // 元の形式、1行のバイト数、データ、読んだ形式、画素。
        type Case<'a> = (GUID, u32, &'a [u8], ColorData, [u32; 4]);
        let cases: [Case<'_>; 8] = [
            (
                GUID_WICPixelFormat24bppRGB,
                8,
                &rgb,
                ColorData::RGB8,
                [0xff01_0203, 0xff04_0506, 0xff07_0809, 0xff0a_0b0c],
            ),
            (
                GUID_WICPixelFormat24bppBGR,
                8,
                &rgb,
                ColorData::RGB8,
                [0xff03_0201, 0xff06_0504, 0xff09_0807, 0xff0c_0b0a],
            ),
            (
                GUID_WICPixelFormat32bppBGR,
                12,
                &rgba,
                ColorData::XRGB8,
                [0xff1e_140a, 0xff03_0201, 0xff06_0504, 0xff09_0807],
            ),
            (
                GUID_WICPixelFormat32bppBGRA,
                12,
                &rgba,
                ColorData::ARGB8,
                [0x801e_140a, 0x0003_0201, 0xff06_0504, 0x4009_0807],
            ),
            (
                GUID_WICPixelFormat32bppRGBA,
                12,
                &rgba,
                ColorData::ARGB8,
                [0x800a_141e, 0x0001_0203, 0xff04_0506, 0x4007_0809],
            ),
            (
                // 17 * 255 / 51 = 85のように、割り切れる値にする。
                GUID_WICPixelFormat32bppPBGRA,
                8,
                &premultiplied,
                ColorData::ARGB8,
                [0x3300_55ff, 0, 0xff03_0201, 0x55ff_0000],
            ),
            (
                GUID_WICPixelFormat8bppGray,
                2,
                &[0, 1, 128, 255],
                ColorData::ARGB8,
                [0xff00_0000, 0xff01_0101, 0xff80_8080, 0xffff_ffff],
            ),
            (
                GUID_WICPixelFormat32bppRGB,
                12,
                &rgba,
                ColorData::XRGB8,
                [0xff0a_141e, 0xff01_0203, 0xff04_0506, 0xff07_0809],
            ),
        ];
        for (format, stride, data, color_data, expected) in cases {
            // SAFETY: `data`は2行分の長さがあり、WICが複製する。
            let bitmap =
                unsafe { factory().CreateBitmapFromMemory(2, 2, &format, stride, data) }.unwrap();
            let image = read_source(&bitmap).unwrap().into_base_image().unwrap();
            assert_eq!((image.width(), image.height()), (2, 2));
            assert_eq!(image.color_data(), color_data);
            let actual = [(0, 0), (1, 0), (0, 1), (1, 1)]
                .map(|(x, y)| image.get_pixel(x, y).unwrap().to_argb());
            assert_eq!(actual, expected, "{format:?}");
        }
    }

    #[test]
    fn 大きすぎる画像をエラーにする() {
        let _com = Com::initialize().unwrap();
        let (width, height) = (16385, 16384);
        // SAFETY: 引数は有効な定数への参照と値。
        let bitmap = unsafe {
            factory().CreateBitmap(
                width,
                height,
                &GUID_WICPixelFormat1bppIndexed,
                WICBitmapCacheOnDemand,
            )
        }
        .unwrap();
        let expected = Error::ImageFile(ImageError::InvalidSize { width, height }.into());
        assert_eq!(source_size(&bitmap), Err(expected.clone()));
        assert_eq!(read_source(&bitmap).map(drop), Err(expected));
    }

    #[test]
    fn 空のデータでは組み込みの処理のエラーを返す() {
        let com = Com::initialize().unwrap();
        let error = ImageFileError::UnknownFormat;
        let expected = Err(Error::ImageFile(error.clone()));
        assert_eq!(image_size(&com, b"", error), expected);
    }
}
