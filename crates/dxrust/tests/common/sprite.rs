//! 画像の変形描画の試験で使う、画素の位置が分かる画像と、位置の比較。

#![allow(dead_code, reason = "試験の実行ファイルごとに、使う関数が異なるため")]

use dxrust::{Dx, Graph, testing::Image};

use super::{
    graph::{Rgba, opaque_graph},
    scene::in_polygon,
};

pub const BACK: Rgba = [9, 8, 7, 6];

/// 画面の座標。
pub type Position = (f64, f64);

/// 列と行の番号が、赤と緑から分かる色。
pub fn texel(column: u32, row: u32) -> Rgba {
    [column as u8 + 20, row as u8 + 20, 200, 255]
}

/// どの画素も違う色の、大きさが`width`×`height`の画像。
pub fn sheet(dx: &Dx, width: u32, height: u32) -> Graph {
    let pixels: Vec<_> = (0..width * height)
        .map(|i| texel(i % width, i / width))
        .collect();
    opaque_graph(dx, width, &pixels)
}

/// 画素ごとに、`expected`が返す画像の画素か、`None`なら背景になっていることを確かめる。
#[track_caller]
pub fn assert_texels(image: &Image, expected: impl Fn(i32, i32) -> Option<(i32, i32)>) {
    super::assert_pixels(image, |x, y| {
        expected(x as i32, y as i32).map_or(BACK, |(column, row)| texel(column as u32, row as u32))
    });
}

/// 画素の中心ごとに、`expected`が返す画像の座標の画素か、`None`なら背景になっていることを確かめる。
///
/// 画像の画素の境から0.01画素以内の座標では、計算の誤差で隣の画素になってもよい。
#[track_caller]
pub fn assert_mapped(image: &Image, expected: impl Fn(u32, u32) -> Option<Position>) {
    let mut drawn = 0;
    for y in 0..image.height {
        for x in 0..image.width {
            let actual = image.pixel(x, y);
            let Some((u, v)) = expected(x, y) else {
                assert_eq!(actual, BACK, "画素({x}, {y})");
                continue;
            };
            drawn += 1;
            let [column, row, blue, alpha] = actual;
            assert_eq!([blue, alpha], [200, 255], "画素({x}, {y}): {u}, {v}");
            for (actual, expected) in [(column, u), (row, v)] {
                let start = f64::from(actual) - 20.0;
                assert!(
                    (start - 0.01..start + 1.01).contains(&expected),
                    "画素({x}, {y})は{actual:?}で、画像の({u}, {v})ではない"
                );
            }
        }
    }
    assert!(drawn > 0, "何も描かれない");
}

/// 画像の左上、右上、右下、左下を`corners`に置いた平行四辺形の、画素の中心にある画像の座標。
///
/// 画素の中心が辺に近すぎる入力ではパニックする。
#[track_caller]
pub fn parallelogram(
    corners: [Position; 4],
    (width, height): (f64, f64),
    x: u32,
    y: u32,
) -> Option<Position> {
    if !in_polygon(&corners, x, y) {
        return None;
    }
    let [origin, right, _, down] = corners;
    let (a, c) = (right.0 - origin.0, right.1 - origin.1);
    let (b, d) = (down.0 - origin.0, down.1 - origin.1);
    let (x, y) = (f64::from(x) + 0.5 - origin.0, f64::from(y) + 0.5 - origin.1);
    let determinant = a * d - b * c;
    Some((
        (d * x - b * y) / determinant * width,
        (a * y - c * x) / determinant * height,
    ))
}
