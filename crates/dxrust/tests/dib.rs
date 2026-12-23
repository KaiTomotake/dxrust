//! GDIのビットマップと、`BITMAPINFO`で表す画素のデータの試験です。
#![cfg(windows)]

mod common;

use common::TempDir;
use dxrust::{
    BaseImage,
    BmpInfo,
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorU8,
    CoreError,
    DibGraph,
    DibGraphOptions,
    Error,
    ImageError,
    ImageFileError,
    LoadImageOptions,
    PackedFormat,
    Palette,
    ShavedMode,
    conv_bitmap_to_graph_image,
    conv_graph_image_to_bitmap,
    windows::Win32::Graphics::Gdi::{
        BI_BITFIELDS,
        BI_RGB,
        BI_RLE8,
        BITMAPINFOHEADER,
        CreateCompatibleDC,
        DIBSECTION,
        DeleteDC,
        DeleteObject,
        GetDIBColorTable,
        GetObjectW,
        HBITMAP,
        RGBQUAD,
        SelectObject,
    },
};

const DEFAULT: DibGraphOptions = DibGraphOptions {
    color_data: None,
    shaved_mode: ShavedMode::None,
};

fn info(size: (i32, i32), bit_count: u16, compression: u32) -> BmpInfo {
    BmpInfo {
        header: BITMAPINFOHEADER {
            biSize: 40,
            biWidth: size.0,
            biHeight: size.1,
            biPlanes: 1,
            biBitCount: bit_count,
            biCompression: compression,
            ..Default::default()
        },
        colors: [RGBQUAD::default(); 256],
    }
}

fn quad(red: u8, green: u8, blue: u8) -> RGBQUAD {
    RGBQUAD {
        rgbBlue: blue,
        rgbGreen: green,
        rgbRed: red,
        rgbReserved: 0,
    }
}

fn argb_image(width: u32, pixels: &[u32]) -> BaseImage {
    let height = pixels.len() as u32 / width;
    let data = pixels.iter().flat_map(|pixel| pixel.to_le_bytes());
    BaseImage::from_raw(
        width,
        height,
        ColorData::ARGB8,
        width as usize * 4,
        data.collect(),
    )
    .unwrap()
}

/// 番号`i`の色が、赤が`i`、緑が1、青が2のパレットを持つイメージ。
fn palette_image(size: (u32, u32), pitch: usize, data: &[u8]) -> BaseImage {
    let mut image =
        BaseImage::from_raw(size.0, size.1, ColorData::PAL8, pitch, data.to_vec()).unwrap();
    *image.palette_mut().unwrap() =
        Palette::new(std::array::from_fn(|i| ColorU8::new(i as u8, 1, 2, 255)));
    image
}

fn pixels(image: &BaseImage) -> Vec<u32> {
    let rect = image.rect();
    (0..rect.bottom)
        .flat_map(|y| (0..rect.right).map(move |x| (x, y)))
        .map(|(x, y)| image.get_pixel(x, y).unwrap().to_argb())
        .collect()
}

/// DIBセクションの情報。ビットマップが解放されていれば`None`を返す。
fn section(bitmap: HBITMAP) -> Option<DIBSECTION> {
    let mut section = DIBSECTION::default();
    let size = size_of::<DIBSECTION>() as i32;
    // SAFETY: `section`は、`size`バイトの書き込み可能な領域である。
    let written = unsafe {
        GetObjectW(
            bitmap.into(),
            size,
            Some(std::ptr::from_mut(&mut section).cast()),
        )
    };
    (written == size).then_some(section)
}

/// ビットマップの、画素のデータの全体。
fn bits(graph: &DibGraph) -> Vec<u8> {
    let bitmap = section(graph.handle()).unwrap().dsBm;
    let len = bitmap.bmWidthBytes as usize * bitmap.bmHeight as usize;
    // SAFETY: DIBセクションの画素の領域は`len`バイトで、`graph`が生きている間は有効である。
    unsafe { std::slice::from_raw_parts(bitmap.bmBits.cast::<u8>(), len) }.to_vec()
}

#[test]
fn bitmapinfoからイメージを作る() {
    // 32ビットの形式の上位の8ビットは、アルファとして扱わない。
    let data = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
    let image = conv_bitmap_to_graph_image(&info((1, 2), 32, BI_RGB.0), &data).unwrap();
    assert_eq!(image.color_data(), ColorData::XRGB8);
    assert_eq!(pixels(&image), [0xff77_6655, 0xff33_2211]);
    let image = conv_bitmap_to_graph_image(&info((1, -2), 32, BI_RGB.0), &data).unwrap();
    assert_eq!(pixels(&image), [0xff33_2211, 0xff77_6655]);

    let mut fields = info((2, 1), 16, BI_BITFIELDS.0);
    fields.colors[0].rgbGreen = 0xf8;
    (fields.colors[1].rgbGreen, fields.colors[1].rgbBlue) = (0x07, 0xe0);
    fields.colors[2].rgbBlue = 0x1f;
    // アルファのマスクではないので、使わない。
    fields.colors[3].rgbBlue = 0xff;
    let image = conv_bitmap_to_graph_image(&fields, &[0, 0xf8, 0xe0, 0x07]).unwrap();
    assert_eq!(image.color_data(), ColorData::R5G6B5);
    assert_eq!(pixels(&image), [0xffff_0000, 0xff00_ff00]);
}

#[test]
fn bitmapinfoのパレットを使う() {
    let mut palette = info((2, 1), 8, BI_RGB.0);
    palette.colors[1] = quad(1, 2, 3);
    palette.colors[255] = quad(4, 5, 6);
    let load = |info: &BmpInfo, data: &[u8]| {
        let image = conv_bitmap_to_graph_image(info, data).unwrap();
        assert_eq!(image.color_data(), ColorData::PAL8);
        pixels(&image)
    };
    // 色数が0なら、256色を全て使う。
    assert_eq!(load(&palette, &[1, 255, 0, 0]), [0xff01_0203, 0xff04_0506]);
    palette.header.biClrUsed = u32::MAX;
    assert_eq!(load(&palette, &[1, 255, 0, 0]), [0xff01_0203, 0xff04_0506]);
    palette.header.biClrUsed = 2;
    assert_eq!(load(&palette, &[1, 255, 0, 0]), [0xff01_0203, 0xff00_0000]);
    palette.header.biCompression = BI_RLE8.0;
    assert_eq!(load(&palette, &[2, 1, 0, 1]), [0xff01_0203; 2]);
}

#[test]
fn 不正なbitmapinfoを拒否する() {
    let mut invalid = info((1, 1), 24, BI_RGB.0);
    for size in [0, 12, 39, 41, 108] {
        invalid.header.biSize = size;
        assert!(matches!(
            conv_bitmap_to_graph_image(&invalid, &[0; 4]),
            Err(Error::Core(CoreError::InvalidArgument {
                name: "bmp_info",
                ..
            }))
        ));
    }
    let load = |info: &BmpInfo, data: &[u8]| match conv_bitmap_to_graph_image(info, data) {
        Err(Error::ImageFile(error)) => error,
        result => panic!("{result:?}"),
    };
    assert!(matches!(
        load(&info((1, 2), 24, BI_RGB.0), &[0; 6]),
        ImageFileError::Truncated { .. }
    ));
    assert!(matches!(
        load(&info((1, 0), 24, BI_RGB.0), &[0; 4]),
        ImageFileError::Image(ImageError::InvalidSize { .. })
    ));
    assert!(matches!(
        load(&info((1, 1), 2, BI_RGB.0), &[0; 4]),
        ImageFileError::Unsupported { .. }
    ));
}

#[test]
fn イメージをbitmapinfoに変換する() {
    let image = argb_image(1, &[0x1122_3344, 0x5566_7788]);
    let (result, data) = conv_graph_image_to_bitmap(&image, false).unwrap();
    assert_eq!(result, info((1, -2), 24, BI_RGB.0));
    assert_eq!(data, [0x44, 0x33, 0x22, 0, 0x88, 0x77, 0x66, 0]);
    let loaded = conv_bitmap_to_graph_image(&result, &data).unwrap();
    assert_eq!(pixels(&loaded), [0xff22_3344, 0xff66_7788]);

    // 行の間隔は、元のイメージに関わらず4の倍数になる。
    let image = palette_image((3, 2), 5, &[1, 2, 3, 0xee, 0xee, 4, 5, 255]);
    let (result, data) = conv_graph_image_to_bitmap(&image, false).unwrap();
    let mut expected = info((3, -2), 8, BI_RGB.0);
    expected.colors = std::array::from_fn(|i| quad(i as u8, 1, 2));
    assert_eq!(result, expected);
    assert_eq!(data, [1, 2, 3, 0, 4, 5, 255, 0]);
    let (result, data) = conv_graph_image_to_bitmap(&image, true).unwrap();
    assert_eq!(result, info((3, -2), 24, BI_RGB.0));
    assert_eq!(data[..12], [2, 1, 1, 2, 1, 2, 2, 1, 3, 0, 0, 0]);
}

#[test]
fn ビットマップを作る() {
    let image = argb_image(1, &[0x1122_3344, 0x5566_7788]);
    let graph = DibGraph::new(&image, &DEFAULT).unwrap();
    let section_info = section(graph.handle()).unwrap();
    assert_eq!(
        (section_info.dsBm.bmWidth, section_info.dsBm.bmHeight),
        (1, 2)
    );
    assert_eq!(section_info.dsBm.bmBitsPixel, 24);
    assert_eq!(bits(&graph), [0x44, 0x33, 0x22, 0, 0x88, 0x77, 0x66, 0]);

    // 形式を指定する。
    let argb8 = [0x44, 0x33, 0x22, 0x11, 0x88, 0x77, 0x66, 0x55];
    // 使わないビットは1になる。
    let xrgb8 = [0x44, 0x33, 0x22, 0xff, 0x88, 0x77, 0x66, 0xff];
    for (color_data, bit_count, expected) in [
        (ColorData::RGB8, 24, None),
        (ColorData::ARGB8, 32, Some(argb8)),
        (ColorData::XRGB8, 32, Some(xrgb8)),
    ] {
        let options = DibGraphOptions {
            color_data: Some(color_data),
            ..DEFAULT
        };
        let graph = DibGraph::new(&image, &options).unwrap();
        assert_eq!(section(graph.handle()).unwrap().dsBm.bmBitsPixel, bit_count);
        let expected = expected.unwrap_or([0x44, 0x33, 0x22, 0, 0x88, 0x77, 0x66, 0]);
        assert_eq!(bits(&graph), expected);
    }
}

#[test]
fn ハイカラーのビットマップを作る() {
    // 白、赤、緑、青。
    let image = argb_image(4, &[0xffff_ffff, 0xffff_0000, 0xff00_ff00, 0xff00_00ff]);
    for (color_data, masks, expected) in [
        (
            ColorData::R5G6B5,
            [0xf800, 0x7e0, 0x1f],
            [0xffff_u16, 0xf800, 0x7e0, 0x1f],
        ),
        (
            ColorData::X1R5G5B5,
            [0x7c00, 0x3e0, 0x1f],
            // 使わないビットは1になる。
            [0xffff, 0xfc00, 0x83e0, 0x801f],
        ),
    ] {
        let options = DibGraphOptions {
            color_data: Some(color_data),
            ..DEFAULT
        };
        let graph = DibGraph::new(&image, &options).unwrap();
        let section = section(graph.handle()).unwrap();
        assert_eq!(section.dsBm.bmBitsPixel, 16);
        assert_eq!(section.dsBitfields, masks);
        let expected: Vec<u8> = expected.iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(bits(&graph), expected);
    }
}

#[test]
fn 任意のマスクのビットマップを作る() {
    // 赤が下位、青が上位の32ビットの形式。
    let image = argb_image(1, &[0x1122_3344]);
    let masks = [0xff, 0xff00, 0xff_0000];
    let format = PackedFormat::new(32, masks[0], masks[1], masks[2], 0xff00_0000).unwrap();
    let options = DibGraphOptions {
        color_data: Some(format.into()),
        ..DEFAULT
    };
    let graph = DibGraph::new(&image, &options).unwrap();
    let section = section(graph.handle()).unwrap();
    assert_eq!(section.dsBm.bmBitsPixel, 32);
    assert_eq!(section.dsBitfields, masks);
    assert_eq!(bits(&graph), [0x22, 0x33, 0x44, 0x11]);
}

#[test]
fn アルファを持つパレットのビットマップを作る() {
    let image = BaseImage::from_raw(3, 1, ColorData::PAL8_ALPHA, 3, vec![1, 2, 255]).unwrap();
    for color_data in [None, Some(ColorData::PAL8), Some(ColorData::PAL8_ALPHA)] {
        let options = DibGraphOptions {
            color_data,
            ..DEFAULT
        };
        let graph = DibGraph::new(&image, &options).unwrap();
        assert_eq!(section(graph.handle()).unwrap().dsBm.bmBitsPixel, 8);
        assert_eq!(bits(&graph), [1, 2, 255, 0]);
    }
}

#[test]
fn 画質の劣化を抑えてビットマップを作る() {
    // 減色の結果は、`color_match_blt`と同じになる。
    let image = argb_image(8, &[0xff84_8484; 64]);
    let r5g6b5 = ColorData::R5G6B5;
    let create = |shaved_mode| {
        let options = DibGraphOptions {
            color_data: Some(r5g6b5),
            shaved_mode,
        };
        bits(&DibGraph::new(&image, &options).unwrap())
    };
    for shaved_mode in [ShavedMode::Dither, ShavedMode::Diffuse] {
        let mut expected = BaseImage::new(8, 8, r5g6b5).unwrap();
        let options = dxrust::ColorMatchBltOptions {
            shaved_mode,
            ..Default::default()
        };
        image
            .color_match_blt(image.rect(), &mut expected, 0, 0, &options)
            .unwrap();
        assert_eq!(create(shaved_mode), expected.data());
        assert_ne!(create(shaved_mode), create(ShavedMode::None));
    }
}

#[test]
fn パレットを使うビットマップを作る() {
    let image = palette_image((3, 1), 3, &[1, 2, 255]);
    let graph = DibGraph::new(&image, &DEFAULT).unwrap();
    assert_eq!(section(graph.handle()).unwrap().dsBm.bmBitsPixel, 8);
    assert_eq!(bits(&graph), [1, 2, 255, 0]);
    let mut colors = [RGBQUAD::default(); 256];
    // SAFETY: 作ったデバイスコンテキストに有効なビットマップを選択し、色を読んでから、元に戻して解放する。
    let count = unsafe {
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, graph.handle().into());
        let count = GetDIBColorTable(dc, 0, &mut colors);
        SelectObject(dc, old);
        assert!(DeleteDC(dc).as_bool());
        count
    };
    assert_eq!(count, 256);
    assert_eq!(colors, std::array::from_fn(|i| quad(i as u8, 1, 2)));

    // 形式を指定すれば、色に変換する。
    let options = DibGraphOptions {
        color_data: Some(ColorData::RGB8),
        ..DEFAULT
    };
    let graph = DibGraph::new(&image, &options).unwrap();
    assert_eq!(bits(&graph), [2, 1, 1, 2, 1, 2, 2, 1, 255, 0, 0, 0]);
}

#[test]
fn ビットマップにできない形式を拒否する() {
    let image = argb_image(1, &[0]);
    for color_data in [
        PackedFormat::new(24, 0xff, 0xff00, 0xff_0000, 0)
            .unwrap()
            .into(),
        ColorData::ARGBF16,
        ColorData::ARGBF32,
        ChannelFormat::new(4, ChannelType::U8).unwrap().into(),
    ] {
        let options = DibGraphOptions {
            color_data: Some(color_data),
            ..DEFAULT
        };
        assert_eq!(
            DibGraph::new(&image, &options),
            Err(ImageError::UnsupportedFormat.into())
        );
    }
    // 色を持つ画像から、パレットは作れない。
    for color_data in [ColorData::PAL8, ColorData::PAL8_ALPHA] {
        let options = DibGraphOptions {
            color_data: Some(color_data),
            ..DEFAULT
        };
        assert_eq!(
            DibGraph::new(&image, &options),
            Err(ImageError::UnsupportedFormat.into())
        );
    }
}

#[test]
fn ビットマップを1回だけ解放する() {
    let image = argb_image(1, &[0]);
    let graph = DibGraph::new(&image, &DEFAULT).unwrap();
    let handle = graph.handle();
    assert!(section(handle).is_some());
    drop(graph);
    assert!(section(handle).is_none());

    let handle = DibGraph::new(&image, &DEFAULT).unwrap().into_handle();
    assert!(section(handle).is_some());
    // SAFETY: 所有権を受け取ったビットマップを、1回だけ解放する。
    assert!(unsafe { DeleteObject(handle.into()) }.as_bool());
}

#[test]
fn 画像ファイルからビットマップを作る() {
    let _lock = common::lock();
    let dir = TempDir::new();
    let dx = common::builder()
        .not_win(true)
        .not_draw(true)
        .init()
        .unwrap();
    // 2×1のARGB画像。
    let header = b"BGRA\x08\x08\x08\x08\x02\0\0\0\x01\0\0\0";
    let file = |pixels: [u8; 8]| [&header[..], &pixels].concat();
    let color = file([1, 2, 3, 255, 4, 5, 6, 255]);
    let reversed = [4, 5, 6, 1, 2, 3, 0, 0];
    let path = dir.write("a.dat", &color);
    let load = LoadImageOptions {
        reverse: true,
        ..Default::default()
    };
    let graph = dx.create_dib_graph(&path, &load, &DEFAULT).unwrap();
    assert_eq!(bits(&graph), reversed);
    let graph = dx.create_dib_graph_to_mem(&color, &load, &DEFAULT).unwrap();
    assert_eq!(bits(&graph), reversed);

    let (graph, mask) = dx
        .create_dib_graph_plus_alpha(&path, &load, &DEFAULT)
        .unwrap();
    assert_eq!(bits(&graph), reversed);
    assert_eq!(mask, None);
    let mask_path = dir.write("a_a.dat", file([7, 7, 7, 255, 8, 8, 8, 255]));
    let (graph, mask) = dx
        .create_dib_graph_plus_alpha(&path, &load, &DEFAULT)
        .unwrap();
    // ビットマップは、`Dx`の終了後も使える。
    dx.end().unwrap();
    assert_eq!(bits(&graph), reversed);
    assert_eq!(bits(&mask.unwrap()), [8, 8, 8, 7, 7, 7, 0, 0]);

    let dx = common::builder()
        .not_win(true)
        .not_draw(true)
        .init()
        .unwrap();
    // ビットマップの設定に従う。
    let argb8 = DibGraphOptions {
        color_data: Some(ColorData::ARGB8),
        ..DEFAULT
    };
    let (graph, mask) = dx
        .create_dib_graph_plus_alpha(&path, &load, &argb8)
        .unwrap();
    for graph in [
        graph,
        mask.unwrap(),
        dx.create_dib_graph(&path, &load, &argb8).unwrap(),
        dx.create_dib_graph_to_mem(&color, &load, &argb8).unwrap(),
    ] {
        assert_eq!(section(graph.handle()).unwrap().dsBm.bmBitsPixel, 32);
    }

    dir.write("a_a.dat", "text");
    let unknown = Error::ImageFile(ImageFileError::UnknownFormat);
    for result in [
        dx.create_dib_graph_plus_alpha(&path, &load, &DEFAULT)
            .map(drop),
        dx.create_dib_graph(&mask_path, &load, &DEFAULT).map(drop),
        dx.create_dib_graph_to_mem(b"text", &load, &DEFAULT)
            .map(drop),
    ] {
        assert_eq!(result, Err(unknown.clone()));
    }
}
