//! 画像の一部を使う画像と、画像の分割の試験。
//!
//! 期待値は、原典の`DxGraphics.cpp`の処理と、`docs/differences.md`の仕様から決めた。

#![cfg(windows)]

mod common;

use common::{
    TempDir,
    graph::{Rgba, base_image, clear, color, rgba, screen},
};
use dxrust::{
    AlphaMasked,
    BaseImage,
    ChannelFormat,
    ChannelType,
    ColorData,
    CompressedFormat,
    CoreError,
    Dx,
    Error,
    Graph,
    GraphColorBitDepth,
    GraphData,
    GraphDivision,
    GraphOptions,
    GraphSource,
    GraphicsError,
    ImageError,
    Rect,
    TextureFormat,
    TextureImage,
    TransColor,
    testing::{read_back_compressed_graph, read_back_graph, read_back_graph_surface},
};

const BACK: Rgba = [9, 8, 7, 6];
const KEY: Rgba = [250, 3, 77, 255];

fn invalid_rect<T>(left: i32, top: i32, right: i32, bottom: i32) -> Result<T, Error> {
    let rect = Rect::new(left, top, right, bottom);
    Err(Error::Core(CoreError::Image(ImageError::InvalidRect(rect))))
}

fn is_invalid_argument<T>(result: Result<T, Error>, expected: &str) -> bool {
    matches!(
        result,
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) if name == expected
    )
}

fn rgba8() -> ColorData {
    ChannelFormat::new(4, ChannelType::U8).unwrap().into()
}

/// 場所ごとに違う、不透明な色。
fn pattern(x: u32, y: u32) -> Rgba {
    [
        20 + x as u8 * 16,
        30 + y as u8 * 24,
        200 - x as u8 * 3 - y as u8 * 5,
        255,
    ]
}

/// `pattern`を、色が重ならないように変えたもの。
fn pattern2(x: u32, y: u32) -> Rgba {
    let [r, g, b, a] = pattern(x, y);
    [g, b, r, a]
}

fn pixels_of(width: u32, height: u32, pixel: impl Fn(u32, u32) -> Rgba) -> Vec<Rgba> {
    (0..width * height)
        .map(|i| pixel(i % width, i / width))
        .collect()
}

fn image_of(width: u32, height: u32, pixel: impl Fn(u32, u32) -> Rgba) -> BaseImage {
    base_image(ColorData::ARGB8, width, &pixels_of(width, height, pixel))
}

/// テクスチャの全体の画素。
fn texture(dx: &Dx, graph: &Graph) -> Vec<Rgba> {
    read_back_graph(dx, graph, 0).unwrap().pixels
}

fn init(width: u32, height: u32) -> Dx {
    common::builder().graph_mode(width, height).init().unwrap()
}

/// `graph`を画面の`(1, 1)`に描き、色が変わった画素の色を、`width`×`height`の範囲だけ返す。
/// その外側が変わっていないことも確かめる。
fn draw(dx: &Dx, graph: &Graph, width: u32, height: u32) -> Vec<Rgba> {
    clear(dx, BACK);
    dx.draw_graph(1, 1, graph, false).unwrap();
    let image = screen(dx);
    for y in 0..image.height {
        for x in 0..image.width {
            if !(1..=width).contains(&x) || !(1..=height).contains(&y) {
                assert_eq!(image.pixel(x, y), BACK, "({x}, {y})");
            }
        }
    }
    pixels_of(width, height, |x, y| {
        let [r, g, b, _] = image.pixel(x + 1, y + 1);
        [r, g, b, 255]
    })
}

/// `graph`が、テクスチャの`(left, top)`から`width`×`height`の部分を使い、その部分を描くことを確かめる。
#[track_caller]
fn assert_part(
    dx: &Dx,
    graph: &Graph,
    (left, top): (u32, u32),
    (width, height): (u32, u32),
    pixel: impl Fn(u32, u32) -> Rgba,
) {
    assert_eq!(dx.graph_size(graph), Ok((width, height)));
    let rect = Rect::new(
        left as i32,
        top as i32,
        (left + width) as i32,
        (top + height) as i32,
    );
    assert_eq!(dx.graph_use_base_graph_area(graph), Ok(rect));
    let expected = pixels_of(width, height, |x, y| pixel(left + x, top + y));
    assert_eq!(draw(dx, graph, width, height), expected);
}

fn options() -> GraphOptions {
    GraphOptions::default()
}

fn reverse() -> GraphOptions {
    GraphOptions {
        reverse: true,
        ..Default::default()
    }
}

// 派生

#[test]
fn 画像の一部を使う画像を作る() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let atlas = dx
        .create_graph(&image_of(9, 7, pattern), &options())
        .unwrap();
    for (left, top, right, bottom) in [
        (0, 0, 9, 7),
        (0, 0, 1, 1),
        (2, 3, 5, 4),
        (8, 6, 9, 7),
        (4, 0, 9, 7),
        (1, 5, 8, 7),
    ] {
        let part = dx
            .derivation_graph(&atlas, Rect::new(left, top, right, bottom))
            .unwrap();
        let size = ((right - left) as u32, (bottom - top) as u32);
        assert_part(&dx, &part, (left as u32, top as u32), size, pattern);
        assert_eq!(dx.graph_texture_size(&part), Ok((9, 7)));
        assert_eq!(dx.graph_size_f(&part), Ok((size.0 as f32, size.1 as f32)));
        assert_eq!(dx.graph_num(), 2);
    }

    // 一部をさらに分けると、位置を足す。
    let part = dx.derivation_graph(&atlas, Rect::new(2, 1, 8, 6)).unwrap();
    let nested = dx.derivation_graph(&part, Rect::new(3, 2, 6, 5)).unwrap();
    assert_part(&dx, &nested, (5, 3), (3, 3), pattern);
    // 元の画像の内側でも、一部の外側は使えない。
    assert_eq!(
        dx.derivation_graph(&part, Rect::new(3, 2, 7, 5))
            .map(|_| ()),
        invalid_rect(3, 2, 7, 5)
    );
    // 元の画像を破棄しても使える。
    drop((atlas, part));
    assert_eq!(dx.graph_num(), 1);
    assert_part(&dx, &nested, (5, 3), (3, 3), pattern);
    // 小数の座標にも描ける。
    clear(&dx, BACK);
    dx.draw_graph_f(2.0, 1.0, &nested, false).unwrap();
    assert_eq!(screen(&dx).pixel(2, 1)[..3], pattern(5, 3)[..3]);
}

#[test]
fn はみ出す範囲と空の範囲はエラーになる() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let graph = dx
        .create_graph(&image_of(4, 3, pattern), &options())
        .unwrap();
    for (left, top, right, bottom) in [
        (-1, 0, 2, 2),
        (0, -1, 2, 2),
        (0, 0, 5, 2),
        (0, 0, 2, 4),
        (4, 0, 5, 1),
        (1, 1, 1, 2),
        (1, 1, 2, 1),
        (2, 1, 1, 2),
        (1, 2, 2, 1),
        (i32::MIN, 0, i32::MAX, 1),
        (i32::MAX, 0, i32::MIN, 1),
    ] {
        assert_eq!(
            dx.derivation_graph(&graph, Rect::new(left, top, right, bottom))
                .map(|_| ()),
            invalid_rect(left, top, right, bottom)
        );
    }
    let nan = f32::NAN;
    let inf = f32::INFINITY;
    for [x, y, width, height] in [
        [-0.5, 0.0, 1.0, 1.0],
        [0.0, -0.5, 1.0, 1.0],
        [0.0, 0.0, 4.25, 1.0],
        [0.0, 0.0, 1.0, 3.25],
        [3.5, 0.0, 1.0, 1.0],
        [0.0, 0.0, 0.75, 1.0],
        [0.0, 0.0, 1.0, 0.75],
        [0.0, 0.0, -1.0, 1.0],
        [nan, 0.0, 1.0, 1.0],
        [0.0, nan, 1.0, 1.0],
        [0.0, 0.0, nan, 1.0],
        [0.0, 0.0, 1.0, nan],
        [inf, 0.0, 1.0, 1.0],
        [-inf, 0.0, inf, 1.0],
        [0.0, 0.0, inf, 1.0],
    ] {
        assert!(
            is_invalid_argument(
                dx.derivation_graph_f(&graph, x, y, width, height),
                "x, y, width, height"
            ),
            "{x}, {y}, {width}, {height}"
        );
    }
    assert_eq!(dx.graph_num(), 1);
}

#[test]
fn 小数の範囲を使う() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let graph = dx
        .create_graph(&image_of(8, 5, pattern), &options())
        .unwrap();
    let part = dx
        .derivation_graph_f(&graph, 1.25, 2.25, 2.75, 1.75)
        .unwrap();
    // 位置と大きさを切り捨てた、整数の範囲。
    assert_eq!(dx.graph_size(&part), Ok((2, 1)));
    assert_eq!(
        dx.graph_use_base_graph_area(&part),
        Ok(Rect::new(1, 2, 3, 3))
    );
    assert_eq!(dx.graph_size_f(&part), Ok((2.75, 1.75)));
    // 描くときは、小数の範囲を使う。画面の画素の中心の0.5、1.5、2.5が、画像の1.75、2.75、3.75に当たる。
    // 縦も同じで、2.75と3.75に当たる。
    let expected = pixels_of(3, 2, |x, y| pattern(x + 1, y + 2));
    assert_eq!(draw(&dx, &part, 3, 2), expected);

    // さらに分けると、小数のまま足す。1.25 + 0.5 = 1.75なので、画素の中心は2.25に当たる。
    let nested = dx.derivation_graph_f(&part, 0.5, 0.0, 1.0, 1.0).unwrap();
    assert_eq!(draw(&dx, &nested, 1, 1), [pattern(2, 2)]);
    assert_eq!(
        dx.graph_use_base_graph_area(&nested),
        Ok(Rect::new(1, 2, 2, 3))
    );
    // 整数の範囲も、小数の大きさの内側でなければならない。
    assert!(dx.derivation_graph(&part, Rect::new(0, 0, 2, 1)).is_ok());
    assert_eq!(
        dx.derivation_graph(&part, Rect::new(0, 0, 3, 1))
            .map(|_| ()),
        invalid_rect(0, 0, 3, 1)
    );
    // 0.01画素までは、端に合わせる。
    let part = dx
        .derivation_graph_f(&graph, 0.0, 0.0, 8.005, 5.005)
        .unwrap();
    assert_eq!(dx.graph_size_f(&part), Ok((8.0, 5.0)));
    assert!(dx.derivation_graph_f(&graph, 0.0, 0.0, 8.02, 5.0).is_err());
    assert!(dx.derivation_graph_f(&graph, 0.0, 0.0, 8.0, 5.02).is_err());
    // 端に合わせても、画素の範囲の大きさは変わらない。
    let wide = dx
        .create_graph(&image_of(8, 5, pattern), &options())
        .unwrap();
    let part = dx
        .derivation_graph_f(&wide, 4.00001, 2.00001, 4.0, 3.0)
        .unwrap();
    assert_eq!(dx.graph_size(&part), Ok((4, 3)));
    let rect = Rect::new(4, 2, 8, 5);
    assert_eq!(dx.graph_use_base_graph_area(&part), Ok(rect));
    let new = image_of(4, 3, |x, y| pattern2(x + 4, y + 2));
    dx.re_create_graph(&part, &new, &options()).unwrap();
    let expected = pixels_of(8, 5, |x, y| {
        if x >= 4 && y >= 2 {
            pattern2(x, y)
        } else {
            pattern(x, y)
        }
    });
    assert_eq!(texture(&dx, &wide), expected);
    // 画素の範囲の位置は、親の画素の範囲からの位置になる。1.5の中の1.5は、1 + 1で2。
    let half = dx.derivation_graph_f(&wide, 1.5, 0.0, 4.0, 1.0).unwrap();
    let nested = dx.derivation_graph_f(&half, 1.5, 0.0, 1.0, 1.0).unwrap();
    let rect = Rect::new(2, 0, 3, 1);
    assert_eq!(dx.graph_use_base_graph_area(&nested), Ok(rect));
    // 親より少しだけ大きくても、親の画素の範囲から出ない。
    let short = dx.derivation_graph_f(&wide, 1.0, 0.0, 2.995, 1.0).unwrap();
    let nested = dx.derivation_graph_f(&short, 0.0, 0.0, 3.0, 1.0).unwrap();
    let rect = Rect::new(1, 0, 3, 1);
    assert_eq!(dx.graph_use_base_graph_area(&nested), Ok(rect));
    // さらに分けても同じ。
    let nested = dx
        .derivation_graph_f(&part, 2.00001, 1.00001, 2.0, 2.0)
        .unwrap();
    let rect = Rect::new(6, 3, 8, 5);
    assert_eq!(dx.graph_use_base_graph_area(&nested), Ok(rect));
    // 端に合わせて1より小さくなっても、1画素を使う。
    let part = dx
        .derivation_graph_f(&graph, 7.005, 4.005, 1.0, 1.0)
        .unwrap();
    assert_eq!(dx.graph_size(&part), Ok((1, 1)));
    assert_eq!(
        dx.graph_use_base_graph_area(&part),
        Ok(Rect::new(7, 4, 8, 5))
    );
    dx.fill_graph(&part, color(KEY)).unwrap();
    assert_eq!(texture(&dx, &graph)[39], KEY);
}

#[test]
fn 一部を使う画像を塗ると範囲の内側だけが変わる() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let atlas = dx
        .create_graph(&image_of(6, 5, pattern), &options())
        .unwrap();
    let part = dx.derivation_graph(&atlas, Rect::new(1, 2, 5, 4)).unwrap();
    let filled = |rect: Rect| {
        pixels_of(6, 5, move |x, y| {
            if rect.contains_point((x as i32, y as i32)) {
                KEY
            } else {
                pattern(x, y)
            }
        })
    };
    // 範囲の座標は、一部を使う画像の左上から数える。
    dx.fill_rect_graph(&part, Rect::new(2, 1, 4, 2), color(KEY))
        .unwrap();
    assert_eq!(texture(&dx, &atlas), filled(Rect::new(3, 3, 5, 4)));
    // 元の画像の内側でも、一部の外側は塗れない。
    for (left, top, right, bottom) in [(0, 0, 5, 1), (0, 0, 1, 3), (-1, 0, 1, 1), (0, -1, 1, 1)] {
        assert_eq!(
            dx.fill_rect_graph(&part, Rect::new(left, top, right, bottom), color(KEY)),
            invalid_rect(left, top, right, bottom)
        );
    }
    dx.fill_graph(&part, color(KEY)).unwrap();
    assert_eq!(texture(&dx, &atlas), filled(Rect::new(1, 2, 5, 4)));
}

#[test]
fn キューブマップは分割できない() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let cube = GraphOptions {
        cube_map: true,
        ..Default::default()
    };
    let graph = dx.make_graph_with_options(2, 2, &cube).unwrap();
    assert!(is_invalid_argument(
        dx.derivation_graph(&graph, Rect::new(0, 0, 1, 1)),
        "graph"
    ));
    assert!(is_invalid_argument(
        dx.derivation_graph_f(&graph, 0.0, 0.0, 1.0, 1.0),
        "graph"
    ));
    let one = GraphDivision::new(1, 1, 1, 2, 2);
    assert!(is_invalid_argument(
        dx.create_div_graph(&Failing, &one, &cube),
        "options"
    ));
    assert!(is_invalid_argument(
        dx.re_create_div_graph(&[graph], &Failing, &one, &cube),
        "graphs"
    ));
    // 転送先がキューブマップでなければ、設定は無視する。
    let graph = dx.make_graph(2, 2).unwrap();
    let image = image_of(2, 2, pattern);
    dx.re_create_div_graph(std::slice::from_ref(&graph), &image, &one, &cube)
        .unwrap();
    assert_eq!(texture(&dx, &graph), pixels_of(2, 2, pattern));
}

/// 必ず失敗する作成元。
struct Failing;

impl GraphSource for Failing {
    fn graph_data(&self, _: &Dx, _: &GraphOptions) -> Result<GraphData, Error> {
        Err(CoreError::invalid_argument("failing", "試験").into())
    }
}

#[test]
fn 別のdxの画像と描画を使わない設定では使えない() {
    let _lock = common::lock();
    let division = GraphDivision::new(1, 1, 1, 1, 1);
    let old = init(12, 9);
    let graph = old.make_graph(1, 1).unwrap();
    drop(old);
    {
        let dx = init(12, 9);
        let mismatch = || Err(Error::HandleOwnerMismatch);
        let result = dx.derivation_graph(&graph, Rect::new(0, 0, 1, 1));
        assert_eq!(result.map(|_| ()), mismatch());
        let result = dx.derivation_graph_f(&graph, 0.0, 0.0, 1.0, 1.0);
        assert_eq!(result.map(|_| ()), mismatch());
        let result = dx.re_create_div_graph(&[graph], &Failing, &division, &options());
        assert_eq!(result, mismatch());
    }
    let dx = common::builder().not_draw(true).init().unwrap();
    let disabled = || Err(Error::Graphics(GraphicsError::Disabled));
    let result = dx.create_div_graph(&Failing, &division, &options());
    assert_eq!(result.map(|_| ()), disabled());
    let result = dx.re_create_div_graph(&[], &Failing, &division, &options());
    assert_eq!(result, disabled());
}

// 分割

/// `division`の`index`番目の、左上の位置。
fn cell(index: u32, x_num: u32, (x, y): (u32, u32)) -> (u32, u32) {
    (index % x_num * x, index / x_num * y)
}

#[test]
fn 画像を分割する() {
    let _lock = common::lock();
    let dx = init(14, 9);
    let image = image_of(12, 7, pattern);
    let dir = TempDir::new();
    let path = dir.0.join("sheet.dds");
    dx.save_base_image_to_dds(&path, &image).unwrap();
    // 右と下に余りがあってもよい。
    for (all_num, x_num, y_num, x_size, y_size) in [
        (12, 4, 3, 3, 2),
        (7, 4, 3, 3, 2),
        (1, 1, 1, 12, 7),
        (4, 2, 2, 5, 3),
        (3, 12, 9, 1, 1),
    ] {
        let division = GraphDivision::new(all_num, x_num, y_num, x_size, y_size);
        let full_path = dx.convert_full_path(&path, None).unwrap();
        let results = [
            (dx.load_div_graph(&path, &division), Some(full_path)),
            (dx.create_div_graph(&image, &division, &options()), None),
        ];
        assert_eq!(dx.graph_num(), 2 * all_num as usize);
        for (graphs, file_path) in results {
            let graphs = graphs.unwrap();
            assert_eq!(graphs.len(), all_num as usize);
            for (i, graph) in (0..).zip(&graphs) {
                let position = cell(i, x_num, (x_size, y_size));
                assert_part(&dx, graph, position, (x_size, y_size), pattern);
                assert_eq!(dx.graph_texture_size(graph), Ok((12, 7)));
                assert_eq!(dx.graph_file_path(graph), Ok(file_path.clone()));
            }
        }
    }
}

#[test]
fn 間隔を空けて分割する() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let image = image_of(11, 7, pattern);
    // 最後の画像の後ろには、すき間がなくてもよい。
    let base = GraphDivision::new(6, 3, 2, 3, 3);
    for (division, stride) in [
        (base.stride(4, 4), (4, 4)),
        (base.stride(4, 0), (4, 3)),
        (base.stride(0, 4), (3, 4)),
        (base.stride(0, 0), (3, 3)),
        // 重なってもよい。
        (base.stride(1, 2), (1, 2)),
    ] {
        let graphs = dx.create_div_graph(&image, &division, &options()).unwrap();
        for (i, graph) in (0..).zip(&graphs) {
            assert_part(&dx, graph, cell(i, 3, stride), (3, 3), pattern);
        }
    }
    for (stride, rect) in [
        ((5, 4), (10, 0, 13, 3)),
        ((4, 5), (0, 5, 3, 8)),
        ((u32::MAX, 0), (i32::MAX, 0, i32::MAX, 3)),
    ] {
        let division = base.stride(stride.0, stride.1);
        assert_eq!(
            dx.create_div_graph(&image, &division, &options())
                .map(|_| ()),
            invalid_rect(rect.0, rect.1, rect.2, rect.3)
        );
    }
}

#[test]
fn 小数の大きさで分割する() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let image = image_of(10, 7, pattern);
    let graphs = dx
        .create_div_graph(&image, &GraphDivision::new_f(8, 4, 2, 2.5, 3.5), &options())
        .unwrap();
    // 左端は0、2.5、5、7.5。上端は0、3.5。画素の中心が境界に当たらない、整数の位置の画像を描く。
    for (index, left, top) in [(0, 0, 0), (2, 5, 0)] {
        let expected = pixels_of(2, 3, |x, y| pattern(left + x, top + y));
        assert_eq!(draw(&dx, &graphs[index], 2, 3), expected);
    }
    let rects: Vec<_> = graphs
        .iter()
        .map(|graph| dx.graph_use_base_graph_area(graph).unwrap())
        .collect();
    assert_eq!(rects[1], Rect::new(2, 0, 4, 3));
    assert_eq!(rects[3], Rect::new(7, 0, 9, 3));
    assert_eq!(rects[7], Rect::new(7, 3, 9, 6));
    assert_eq!(dx.graph_size_f(&graphs[7]), Ok((2.5, 3.5)));

    // `f32`の8/3は、8/3より少し大きい。端からはみ出す誤差は、無視する。
    let third = 8.0_f32 / 3.0;
    assert!(f64::from(third) * 3.0 > 8.0);
    let narrow = image_of(8, 7, pattern);
    let graphs = dx
        .create_div_graph(
            &narrow,
            &GraphDivision::new_f(3, 3, 1, third, 7.0),
            &options(),
        )
        .unwrap();
    assert_eq!(
        dx.graph_use_base_graph_area(&graphs[2]),
        Ok(Rect::new(5, 0, 7, 7))
    );
    // `f32`の19.2は、19.2より少し大きい。最後の画像も、同じ大きさになる。
    assert!(f64::from(19.2_f32) * 5.0 + 16.0 > 112.0);
    let wide = image_of(112, 4, |x, y| [x as u8, y as u8, 7, 255]);
    let division = GraphDivision::new_f(6, 6, 1, 16.0, 4.0).stride_f(19.2, 0.0);
    // 左端は0、19.2、38.4、57.6、76.8、96。
    let lefts = [0, 19, 38, 57, 76, 96];
    let graphs = dx.create_div_graph(&wide, &division, &options()).unwrap();
    for (graph, left) in graphs.iter().zip(lefts) {
        let rect = Rect::new(left, 0, left + 16, 4);
        assert_eq!(dx.graph_use_base_graph_area(graph), Ok(rect));
    }
    // 反転すると、同じ画素の、反対側の範囲になる。
    let graphs = dx.create_div_graph(&wide, &division, &reverse()).unwrap();
    for (graph, left) in graphs.iter().zip(lefts) {
        let rect = Rect::new(96 - left, 0, 112 - left, 4);
        assert_eq!(dx.graph_use_base_graph_area(graph), Ok(rect));
    }
    // 間隔だけを小数にする。
    let division = GraphDivision::new(3, 3, 1, 2, 2).stride_f(3.25, 0.0);
    let graphs = dx.create_div_graph(&image, &division, &options()).unwrap();
    // 6.5から8.5。
    assert_eq!(
        dx.graph_use_base_graph_area(&graphs[2]),
        Ok(Rect::new(6, 0, 8, 2))
    );
    assert_eq!(
        dx.create_div_graph(
            &image,
            &GraphDivision::new_f(4, 4, 1, 2.51, 1.0),
            &options()
        )
        .map(|_| ()),
        invalid_rect(7, 0, 11, 1)
    );
}

#[test]
fn 反転して分割しても番号と絵柄の対応は変わらない() {
    let _lock = common::lock();
    let dx = init(14, 9);
    // 余りとすき間がある場合も確かめる。
    for (width, division, stride) in [
        (9, GraphDivision::new(6, 3, 2, 3, 2), (3, 2)),
        (11, GraphDivision::new(6, 3, 2, 3, 2), (3, 2)),
        (12, GraphDivision::new(5, 3, 2, 3, 2).stride(4, 3), (4, 3)),
    ] {
        let image = image_of(width, 5, pattern);
        let graphs = dx.create_div_graph(&image, &division, &reverse()).unwrap();
        for (i, graph) in (0..).zip(&graphs) {
            let (left, top) = cell(i, 3, stride);
            let expected = pixels_of(3, 2, |x, y| pattern(left + 2 - x, top + y));
            assert_eq!(draw(&dx, graph, 3, 2), expected, "{width}、{i}番目");
        }
    }
    // 小数の大きさ。元の2.5から5は、画素では2から4で、反転した画像の6から8に当たる。
    let image = image_of(10, 1, pattern);
    let division = GraphDivision::new_f(4, 4, 1, 2.5, 1.0);
    let graphs = dx.create_div_graph(&image, &division, &reverse()).unwrap();
    assert_eq!(
        dx.graph_use_base_graph_area(&graphs[1]),
        Ok(Rect::new(6, 0, 8, 1))
    );
    assert_eq!(dx.graph_size_f(&graphs[1]), Ok((2.5, 1.0)));
    // 全体を派生した画像は、元の画像と同じ画素を使う。
    for graph in &graphs {
        let whole = dx.derivation_graph(graph, Rect::new(0, 0, 2, 1)).unwrap();
        assert_eq!(
            dx.graph_use_base_graph_area(&whole),
            dx.graph_use_base_graph_area(graph)
        );
    }
}

#[test]
fn 派生を重ねても画像からはみ出さない() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let atlas = dx.make_graph(16384, 1).unwrap();
    // 左端を少しずつ削ると、位置の丸めの誤差がたまる。
    let step = f32::from_bits((1.0_f32 / 2048.0).to_bits() + 1);
    let mut part = dx
        .derivation_graph_f(&atlas, 8193.0, 0.0, 8191.0, 1.0)
        .unwrap();
    for _ in 0..2100 {
        let (width, _) = dx.graph_size_f(&part).unwrap();
        part = dx
            .derivation_graph_f(&part, step, 0.0, width - step, 1.0)
            .unwrap();
        let rect = dx.graph_use_base_graph_area(&part).unwrap();
        assert!(rect.left >= 8193 && rect.right <= 16384 && !rect.is_empty());
    }
    dx.fill_graph(&part, color(KEY)).unwrap();
    let pixels = texture(&dx, &atlas);
    assert_eq!(pixels[8192], [0; 4]);
    assert_eq!(pixels[8200], KEY);
}

#[test]
fn 非常に大きい作成元を分割する() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let one = ChannelFormat::new(1, ChannelType::U8).unwrap().into();
    // 位置が2^24を超えると、`f32`では表せないことがある。
    let mut image = BaseImage::new(16_777_228, 1, one).unwrap();
    image.data_mut()[16_777_227] = 200;
    image.data_mut()[5_592_409] = 100;
    let division = GraphDivision::new(4, 4, 1, 1, 1).stride(5_592_409, 0);
    let cell = BaseImage::new(1, 1, one).unwrap();
    let graphs: Vec<_> = (0..4)
        .map(|_| dx.create_graph(&cell, &options()).unwrap())
        .collect();
    dx.re_create_div_graph(&graphs, &image, &division, &options())
        .unwrap();
    let values: Vec<_> = graphs
        .iter()
        .map(|graph| read_back_graph_surface(&dx, graph, 0, 0).unwrap().data()[0])
        .collect();
    assert_eq!(values, [0, 100, 0, 200]);
}

#[test]
fn 分割にも作成の設定を適用する() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let image = image_of(4, 2, pattern);
    let source = AlphaMasked {
        image: &image,
        alpha_mask: image_of(4, 2, |x, y| [x as u8 + y as u8 * 4 + 1; 4]),
    };
    let division = GraphDivision::new(2, 2, 1, 2, 2);
    let graphs = dx.create_div_graph(&source, &division, &reverse()).unwrap();
    let expected = pixels_of(4, 2, |x, y| {
        let [r, g, b, _] = pattern(3 - x, y);
        [r, g, b, (3 - x) as u8 + y as u8 * 4 + 1]
    });
    assert_eq!(texture(&dx, &graphs[0]), expected);
    let bit16 = GraphOptions {
        trans_color: TransColor::None,
        color_bit_depth: GraphColorBitDepth::Bit16,
        ..Default::default()
    };
    let graphs = dx.create_div_graph(&image, &division, &bit16).unwrap();
    assert_eq!(
        dx.graph_texture_format(&graphs[1]),
        Ok(ColorData::ARGB4.into())
    );
}

#[test]
fn 不正な分割はエラーになる() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let nan = f32::NAN;
    let inf = f32::INFINITY;
    let valid = GraphDivision::new(1, 1, 1, 2, 2);
    let graph = dx.make_graph(2, 2).unwrap();
    for division in [
        GraphDivision::new(0, 1, 1, 2, 2),
        GraphDivision::new(1, 0, 1, 2, 2),
        GraphDivision::new(1, 1, 0, 2, 2),
        GraphDivision::new(7, 3, 2, 2, 2),
        // 32ビットの積では、0になる。
        GraphDivision::new(u32::MAX, 0x1_0000, 0xFFFF, 2, 2),
        GraphDivision::new(1, 1, 1, 0, 2),
        GraphDivision::new(1, 1, 1, 2, 0),
        GraphDivision::new_f(1, 1, 1, 0.75, 2.0),
        GraphDivision::new_f(1, 1, 1, 2.0, -2.0),
        GraphDivision::new_f(1, 1, 1, nan, 2.0),
        GraphDivision::new_f(1, 1, 1, 2.0, inf),
        valid.stride_f(-1.0, 0.0),
        valid.stride_f(0.0, -1.0),
        valid.stride_f(nan, 0.0),
        valid.stride_f(0.0, inf),
    ] {
        // 作成元を読む前に調べる。
        let result = dx.create_div_graph(&Failing, &division, &options());
        assert!(is_invalid_argument(result, "division"), "{division:?}");
        let graphs = std::slice::from_ref(&graph);
        let result = dx.re_create_div_graph(graphs, &Failing, &division, &options());
        assert!(is_invalid_argument(result, "division"), "{division:?}");
    }
    let result = dx.create_div_graph(&Failing, &valid, &options());
    assert!(is_invalid_argument(result, "failing"));
    // 横と縦の積が32ビットを超えてもよい。
    let image = image_of(2, 2, pattern);
    let huge = GraphDivision::new(2, 0x1_0000, 0x1_0000, 1, 1);
    assert!(dx.create_div_graph(&image, &huge, &options()).is_ok());

    // 使う範囲だけを、はみ出していないか調べる。
    let image = image_of(5, 4, pattern);
    for (division, rect) in [
        (GraphDivision::new(3, 3, 1, 2, 2), (4, 0, 6, 2)),
        (GraphDivision::new(3, 1, 3, 2, 2), (0, 4, 2, 6)),
        (GraphDivision::new(1, 1, 1, 6, 1), (0, 0, 6, 1)),
        (GraphDivision::new(1, 1, 1, 1, 5), (0, 0, 1, 5)),
    ] {
        for options in [options(), reverse()] {
            assert_eq!(
                dx.create_div_graph(&image, &division, &options).map(|_| ()),
                invalid_rect(rect.0, rect.1, rect.2, rect.3)
            );
        }
    }
    let division = GraphDivision::new(2, 3, 3, 2, 2);
    assert!(dx.create_div_graph(&image, &division, &options()).is_ok());
    // すべて破棄すると、テクスチャも解放する。
    assert_eq!(dx.graph_num(), 1);
}

// 分割した画像の作り直し

#[test]
fn 分割した画像の全体を置き換える() {
    let _lock = common::lock();
    let dx = init(12, 9);
    // 間に1画素のすき間がある。
    let division = GraphDivision::new(3, 2, 2, 3, 2).stride(4, 3);
    let dir = TempDir::new();
    let path = dir.0.join("sheet.dds");
    dx.save_base_image_to_dds(&path, &image_of(8, 6, pattern2))
        .unwrap();
    for (create, replace) in [(options(), options()), (reverse(), reverse())] {
        let graphs = dx
            .create_div_graph(&image_of(8, 6, pattern), &division, &create)
            .unwrap();
        clear(&dx, BACK);
        dx.draw_graph(0, 0, &graphs[0], false).unwrap();
        dx.re_create_div_graph(&graphs, &path, &division, &replace)
            .unwrap();
        // すき間と、使わない4番目の範囲も置き換える。
        let expected = pixels_of(8, 6, |x, y| {
            pattern2(if create.reverse { 7 - x } else { x }, y)
        });
        assert_eq!(texture(&dx, &graphs[0]), expected);
        // 先に呼んだ描画は、置き換える前の内容になる。
        let first = pattern(if create.reverse { 2 } else { 0 }, 0);
        assert_eq!(screen(&dx).pixel(0, 0)[..3], first[..3]);
        let full_path = dx.convert_full_path(&path, None).unwrap();
        for graph in &graphs {
            assert_eq!(dx.graph_file_path(graph), Ok(Some(full_path.clone())));
        }
    }
}

#[test]
fn 分割した範囲を対応する画像に転送する() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let division = GraphDivision::new(3, 2, 2, 3, 2).stride(4, 3);
    let old = image_of(8, 6, pattern);
    let new = image_of(8, 6, pattern2);
    // 反転していない画像を、反転した画像で置き換える。すき間は変わらない。
    let graphs = dx.create_div_graph(&old, &division, &options()).unwrap();
    dx.re_create_div_graph(&graphs, &new, &division, &reverse())
        .unwrap();
    let expected = pixels_of(8, 6, |x, y| {
        let (i, j) = (x % 4, y % 3);
        if i < 3 && j < 2 && (x / 4, y / 3) != (1, 1) {
            pattern2(x - i + 2 - i, y)
        } else {
            pattern(x, y)
        }
    });
    assert_eq!(texture(&dx, &graphs[0]), expected);

    // 順序を入れ替えた画像は、番号に従って転送する。
    let mut graphs = dx.create_div_graph(&old, &division, &options()).unwrap();
    graphs.swap(0, 1);
    dx.re_create_div_graph(&graphs, &new, &division, &options())
        .unwrap();
    assert_eq!(draw(&dx, &graphs[0], 3, 2), pixels_of(3, 2, pattern2));
    let second = pixels_of(3, 2, |x, y| pattern2(x + 4, y));
    assert_eq!(draw(&dx, &graphs[1], 3, 2), second);

    // 大きさの違う作成元から、別の並べ方で置き換える。
    let graphs = dx.create_div_graph(&old, &division, &options()).unwrap();
    let row = GraphDivision::new(3, 3, 1, 3, 2);
    dx.re_create_div_graph(&graphs, &image_of(9, 2, pattern2), &row, &options())
        .unwrap();
    for (i, graph) in (0..).zip(&graphs) {
        let expected = pixels_of(3, 2, |x, y| pattern2(x + i * 3, y));
        assert_eq!(draw(&dx, graph, 3, 2), expected);
    }

    // 別々に作った、形式の違う画像。
    let make = |options: &GraphOptions| dx.make_graph_with_options(3, 2, options).unwrap();
    let alpha = GraphOptions {
        alpha_channel: true,
        ..Default::default()
    };
    let bit16 = GraphOptions {
        color_bit_depth: GraphColorBitDepth::Bit16,
        ..alpha.clone()
    };
    let graphs = [make(&alpha), make(&bit16), make(&alpha)];
    dx.re_create_div_graph(&graphs, &new, &division, &options())
        .unwrap();
    assert_eq!(texture(&dx, &graphs[0]), pixels_of(3, 2, pattern2));
    assert_eq!(
        texture(&dx, &graphs[2]),
        pixels_of(3, 2, |x, y| pattern2(x, y + 3))
    );
    let image = read_back_graph_surface(&dx, &graphs[1], 0, 0).unwrap();
    assert_eq!(image.color_data(), ColorData::ARGB4);
    for (x, y) in (0..6).map(|i| (i % 3, i / 3)) {
        // 上位の4ビットnが、n * 17として読める。
        let expected = pattern2(x + 4, y).map(|value| value / 16 * 17);
        let actual = image.get_pixel(x as i32, y as i32).unwrap();
        assert_eq!(rgba(actual), expected);
    }

    // 作った1つの画像でも使える。
    let graph = make(&alpha);
    let one = GraphDivision::new(1, 1, 1, 3, 2);
    dx.re_create_div_graph(std::slice::from_ref(&graph), &new, &one, &options())
        .unwrap();
    assert_eq!(texture(&dx, &graph), pixels_of(3, 2, pattern2));
}

#[test]
fn 小数で分割した画像を置き換える() {
    let _lock = common::lock();
    let dx = init(12, 9);
    // 端に合わせた画像も、同じ分割で置き換えられる。
    let division = GraphDivision::new_f(4, 4, 1, 2.002, 1.0);
    let graphs = dx
        .create_div_graph(&image_of(8, 1, pattern), &division, &options())
        .unwrap();
    for graph in &graphs {
        assert_eq!(dx.graph_size(graph), Ok((2, 1)));
    }
    dx.re_create_div_graph(&graphs, &image_of(8, 1, pattern2), &division, &options())
        .unwrap();
    assert_eq!(texture(&dx, &graphs[0]), pixels_of(8, 1, pattern2));

    // 大きさが違う作成元では、切り捨てた範囲を転送する。
    let division = GraphDivision::new_f(2, 2, 1, 2.5, 1.0);
    let graphs = dx
        .create_div_graph(&image_of(5, 1, pattern), &division, &options())
        .unwrap();
    dx.re_create_div_graph(&graphs, &image_of(6, 1, pattern2), &division, &options())
        .unwrap();
    // 0から2と、2から4だけが変わる。
    let expected = pixels_of(
        5,
        1,
        |x, y| {
            if x < 4 { pattern2(x, y) } else { pattern(x, y) }
        },
    );
    assert_eq!(texture(&dx, &graphs[0]), expected);

    // 切り捨てると同じ範囲になる別の分割では、すき間を変えない。左端は0と2.25、0と2.5。
    let quarter = GraphDivision::new_f(2, 2, 1, 1.0, 1.0).stride_f(2.25, 0.0);
    let half = GraphDivision::new_f(2, 2, 1, 1.0, 1.0).stride_f(2.5, 0.0);
    let graphs = dx
        .create_div_graph(&image_of(4, 1, pattern), &quarter, &options())
        .unwrap();
    dx.re_create_div_graph(&graphs, &image_of(4, 1, pattern2), &half, &options())
        .unwrap();
    let expected = [pattern2(0, 0), pattern(1, 0), pattern2(2, 0), pattern(3, 0)];
    assert_eq!(texture(&dx, &graphs[0]), expected);
    // 反転した小数の範囲は、元の画像の同じ番号の範囲を反転したものになる。
    let graphs = dx
        .create_div_graph(&image_of(5, 1, pattern), &division, &options())
        .unwrap();
    dx.re_create_div_graph(&graphs, &image_of(5, 1, pattern2), &division, &reverse())
        .unwrap();
    let expected = [1, 0, 3, 2].map(|x| pattern2(x, 0));
    let actual = texture(&dx, &graphs[0]);
    assert_eq!(actual[..4], expected);
    assert_eq!(actual[4], pattern(4, 0));
}

#[test]
fn 分割した画像の置き換えにもマスクと設定を適用する() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let division = GraphDivision::new(2, 2, 1, 2, 2);
    let alpha = |x: u32, y: u32| (x * 50 + y * 9 + 3) as u8;
    let mask = image_of(4, 2, |x, y| [alpha(x, y), 0, 0, 255]);
    let new = image_of(4, 2, |x, y| if x == 2 { KEY } else { pattern2(x, y) });
    // 透過色は、アルファを持たないイメージだけで使う。
    let pixel = |x, y| if x == 2 { KEY } else { pattern2(x, y) };
    let opaque_image = base_image(ColorData::RGB8, 4, &pixels_of(4, 2, pixel));
    let trans_color = GraphOptions {
        trans_color: TransColor::Color(color(KEY)),
        ..Default::default()
    };
    let masked = pixels_of(4, 2, |x, y| {
        let [r, g, b, _] = if x == 2 { KEY } else { pattern2(x, y) };
        [r, g, b, alpha(x, y)]
    });
    // 順序を入れ替えると、範囲ごとに転送する。
    for swap in [false, true] {
        let make = || {
            let mut graphs = dx
                .create_div_graph(&image_of(4, 2, pattern), &division, &options())
                .unwrap();
            if swap {
                graphs.swap(0, 1);
            }
            graphs
        };
        let source_x = |x: u32| if swap { (x + 2) % 4 } else { x };
        let graphs = make();
        let source = AlphaMasked {
            image: &new,
            alpha_mask: &mask,
        };
        dx.re_create_div_graph(&graphs, &source, &division, &options())
            .unwrap();
        let expected = pixels_of(4, 2, |x, y| masked[(y * 4 + source_x(x)) as usize]);
        assert_eq!(texture(&dx, &graphs[0]), expected);

        let graphs = make();
        dx.re_create_div_graph(&graphs, &opaque_image, &division, &trans_color)
            .unwrap();
        // 透過色の画素だけが、透明になる。
        let expected = pixels_of(4, 2, |x, _| [u8::from(source_x(x) != 2) * 255; 4]);
        let actual = texture(&dx, &graphs[0]);
        for (actual, expected) in actual.iter().zip(&expected) {
            assert_eq!(actual[3], expected[3]);
        }
        let opaque = |x: u32, y: u32| (source_x(x) != 2).then(|| pattern2(source_x(x), y));
        for (i, actual) in (0..).zip(&actual) {
            if let Some(expected) = opaque(i % 4, i / 4) {
                assert_eq!(*actual, expected);
            }
        }
    }
}

#[test]
fn 複数のテクスチャの画像を置き換える() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let division = GraphDivision::new(2, 2, 1, 2, 2);
    let old = image_of(4, 2, pattern);
    let make = || dx.create_div_graph(&old, &division, &options()).unwrap();
    let (first, second) = (make(), make());
    let dir = TempDir::new();
    let path = dir.0.join("sheet.dds");
    dx.save_base_image_to_dds(&path, &image_of(4, 2, pattern2))
        .unwrap();
    clear(&dx, BACK);
    dx.draw_graph(0, 0, &first[0], false).unwrap();
    dx.draw_graph(2, 0, &second[1], false).unwrap();
    let mixed = [first[0].clone(), second[1].clone()];
    dx.re_create_div_graph(&mixed, &path, &division, &options())
        .unwrap();
    // 渡した画像の範囲だけが変わる。
    let expected = |new_left: bool| {
        pixels_of(4, 2, |x, y| {
            if (x < 2) == new_left {
                pattern2(x, y)
            } else {
                pattern(x, y)
            }
        })
    };
    assert_eq!(texture(&dx, &first[0]), expected(true));
    assert_eq!(texture(&dx, &second[0]), expected(false));
    // 先に呼んだ描画は、置き換える前の内容になる。
    let image = screen(&dx);
    for (x, y) in (0..8).map(|i| (i % 4, i / 4)) {
        assert_eq!(image.pixel(x, y)[..3], pattern(x, y)[..3], "({x}, {y})");
    }
    let full_path = dx.convert_full_path(&path, None).unwrap();
    for graph in &mixed {
        assert_eq!(dx.graph_file_path(graph), Ok(Some(full_path.clone())));
    }
    assert_eq!(dx.graph_file_path(&first[1]), Ok(None));

    // ミップマップは、すべてのテクスチャで作り直す。
    let make = || dx.create_graph(&mip_mapped(1, 2), &options()).unwrap();
    let graphs = [make(), make()];
    let new = image_of(4, 4, |_, y| if y < 2 { [50, 60, 70, 255] } else { KEY });
    let rows = GraphDivision::new(2, 1, 2, 4, 2);
    dx.re_create_div_graph(&graphs, &new, &rows, &options())
        .unwrap();
    for (graph, expected) in graphs.iter().zip([[50, 60, 70, 255], KEY]) {
        let small = read_back_graph(&dx, graph, 1).unwrap().pixels;
        assert_eq!(small, [expected; 2]);
    }
}

/// ミップマップごとに色が違う、4×2の画像。
fn mip_mapped(large: u8, small: u8) -> TextureImage {
    let data = [
        [large, 20, 30, 255].repeat(8),
        [small, 20, 30, 255].repeat(2),
    ]
    .concat();
    TextureImage::new(rgba8().into(), 4, 2, 2, false, data).unwrap()
}

#[test]
fn 分割した画像のミップマップを置き換えるか作り直す() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let division = GraphDivision::new(2, 2, 1, 2, 2);
    let graphs = dx
        .create_div_graph(&mip_mapped(1, 2), &division, &options())
        .unwrap();
    let small = || read_back_graph(&dx, &graphs[0], 1).unwrap().pixels;
    dx.re_create_div_graph(&graphs, &mip_mapped(10, 20), &division, &options())
        .unwrap();
    assert_eq!(small(), [[20, 20, 30, 255]; 2]);
    // 作成元にミップマップがない場合と、範囲ごとに転送する場合。
    let flat = image_of(4, 2, |x, _| if x < 2 { [50, 60, 70, 255] } else { KEY });
    dx.re_create_div_graph(&graphs, &flat, &division, &options())
        .unwrap();
    assert_eq!(small(), [[50, 60, 70, 255], KEY]);
    let swapped = [graphs[1].clone(), graphs[0].clone()];
    dx.re_create_div_graph(&swapped, &flat, &division, &options())
        .unwrap();
    assert_eq!(small(), [KEY, [50, 60, 70, 255]]);
}

#[test]
fn 圧縮形式の分割した画像は全体だけを置き換えられる() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let format = TextureFormat::Compressed(CompressedFormat::Dxt1);
    let old = TextureImage::new(format, 8, 4, 1, false, (0..16).collect()).unwrap();
    let new = TextureImage::new(format, 8, 4, 1, false, (100..116).collect()).unwrap();
    // 圧縮のブロックの途中でも分割できる。
    let division = GraphDivision::new(4, 4, 1, 2, 3);
    let graphs = dx.create_div_graph(&old, &division, &options()).unwrap();
    let decoded = old.convert_normal_format(0, 0).unwrap();
    let expected = pixels_of(2, 3, |x, y| {
        let color = decoded.get_pixel(x as i32 + 6, y as i32).unwrap();
        [color.r, color.g, color.b, 255]
    });
    // 展開の誤差は、形式の仕様で認められている。
    for (actual, expected) in draw(&dx, &graphs[3], 2, 3).iter().zip(&expected) {
        for (actual, expected) in actual.iter().zip(expected) {
            assert!(actual.abs_diff(*expected) <= 3, "{actual} {expected}");
        }
    }
    dx.re_create_div_graph(&graphs, &new, &division, &options())
        .unwrap();
    let data = || read_back_compressed_graph(&dx, &graphs[0], 0, 0).unwrap();
    assert_eq!(data(), new.data());

    let unsupported = || Err(Error::Core(CoreError::Image(ImageError::UnsupportedFormat)));
    let normal = image_of(8, 4, pattern);
    let result = dx.re_create_div_graph(&graphs, &normal, &division, &options());
    assert_eq!(result, unsupported());
    // 読み込めても転送できなければ、パスも変えない。
    let dir = TempDir::new();
    let path = dir.0.join("normal.dds");
    dx.save_base_image_to_dds(&path, &normal).unwrap();
    let result = dx.re_create_div_graph(&graphs, &path, &division, &options());
    assert_eq!(result, unsupported());
    for graph in &graphs {
        assert_eq!(dx.graph_file_path(graph), Ok(None));
    }
    let mut swapped = graphs.clone();
    swapped.swap(0, 1);
    let result = dx.re_create_div_graph(&swapped, &old, &division, &options());
    assert_eq!(result, unsupported());
    // 使えない画像が途中にあれば、先の画像も変えない。
    let first = dx.make_graph(2, 3).unwrap();
    let mixed = [first.clone(), graphs[0].clone()];
    let two = GraphDivision::new(2, 2, 1, 2, 3);
    let result = dx.re_create_div_graph(&mixed, &normal, &two, &options());
    assert_eq!(result, unsupported());
    assert_eq!(texture(&dx, &first), [[0; 4]; 6]);
    assert_eq!(data(), new.data());
}

#[test]
fn 置き換えられない分割はエラーになる() {
    let _lock = common::lock();
    let dx = init(12, 9);
    let division = GraphDivision::new(4, 2, 2, 3, 2);
    let dir = TempDir::new();
    let path = dir.0.join("sheet.dds");
    dx.save_base_image_to_dds(&path, &image_of(6, 4, pattern))
        .unwrap();
    let graphs = dx.load_div_graph(&path, &division).unwrap();
    let new = image_of(6, 4, pattern2);
    let run = |graphs: &[Graph], source: &BaseImage, division: &GraphDivision| {
        dx.re_create_div_graph(graphs, source, division, &options())
    };
    // 数が違う。
    assert!(is_invalid_argument(
        run(&graphs[..3], &new, &division),
        "graphs"
    ));
    let three = GraphDivision::new(3, 2, 2, 3, 2);
    assert!(is_invalid_argument(run(&graphs, &new, &three), "graphs"));
    assert!(is_invalid_argument(run(&[], &new, &three), "graphs"));
    // 大きさが違う。
    for (x_size, y_size) in [(2, 2), (3, 1)] {
        let other = GraphDivision::new(4, 2, 2, x_size, y_size);
        assert!(is_invalid_argument(run(&graphs, &new, &other), "graphs"));
    }
    let mut mixed = graphs.clone();
    mixed[3] = dx.make_graph(3, 3).unwrap();
    assert!(is_invalid_argument(run(&mixed, &new, &division), "graphs"));
    // 作成元が小さい。
    let small = image_of(5, 4, pattern2);
    assert_eq!(run(&graphs, &small, &division), invalid_rect(3, 0, 6, 2));
    let small = image_of(6, 3, pattern2);
    assert_eq!(run(&graphs, &small, &division), invalid_rect(0, 2, 3, 4));
    // アルファマスクの大きさが違う。
    let source = AlphaMasked {
        image: &new,
        alpha_mask: image_of(6, 5, pattern),
    };
    let result = dx.re_create_div_graph(&graphs, &source, &division, &options());
    assert!(is_invalid_argument(result, "alpha_mask"));
    let result = dx.re_create_div_graph(&graphs, &Failing, &division, &options());
    assert!(is_invalid_argument(result, "failing"));

    assert_eq!(texture(&dx, &graphs[0]), pixels_of(6, 4, pattern));
    let full_path = dx.convert_full_path(&path, None).unwrap();
    assert_eq!(dx.graph_file_path(&graphs[0]), Ok(Some(full_path)));
}
