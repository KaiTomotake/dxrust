//! 2D描画に使う変換行列の試験。

#![cfg(windows)]

mod common;

use common::{
    assert_pixels,
    graph::{Rgba, clear, opaque_graph, screen},
};
use dxrust::{CoreError, Dx, Error, Graph, Matrix, MatrixD, Rect, Vector, VectorD};

const BACK: Rgba = [9, 8, 7, 255];

/// 画素ごとに違う色。
fn pattern(x: u32, y: u32) -> Rgba {
    [
        (x * 7 + 1) as u8,
        (y * 11 + 1) as u8,
        (x * 3 + y * 5) as u8,
        255,
    ]
}

fn pattern_graph(dx: &Dx, width: u32, height: u32) -> Graph {
    let pixels: Vec<_> = (0..width * height)
        .map(|i| pattern(i % width, i / width))
        .collect();
    opaque_graph(dx, width, &pixels)
}

fn scaling(x: f32, y: f32) -> Matrix {
    Matrix::scaling(Vector::new(x, y, 1.0))
}

fn translation(x: f32, y: f32) -> Matrix {
    Matrix::translation(Vector::new(x, y, 0.0))
}

/// `(left, top)`に描いた`width`×`height`の画像の画素を、`source`が返す画像の座標から求める。
#[track_caller]
fn assert_drawn(dx: &Dx, rect: Rect, source: impl Fn(u32, u32) -> (u32, u32)) {
    assert_pixels(&screen(dx), |x, y| {
        let inside = (rect.left..rect.right).contains(&(x as i32))
            && (rect.top..rect.bottom).contains(&(y as i32));
        if inside {
            let (x, y) = source(x - rect.left as u32, y - rect.top as u32);
            pattern(x, y)
        } else {
            BACK
        }
    });
}

#[test]
fn 拡大と平行移動() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 20, 10);
    clear(&dx, BACK);
    // 横を2倍、縦を3倍にしてから、(5, 7)だけ動かす。描く位置の(10, 4)も変換される。
    dx.set_transform_to_2d(scaling(2.0, 3.0) * translation(5.0, 7.0))
        .unwrap();
    dx.draw_graph(10, 4, &graph, false).unwrap();
    assert_drawn(&dx, Rect::new(25, 19, 65, 49), |x, y| (x / 2, y / 3));

    // 元に戻すと、変換しない。
    dx.reset_transform_to_2d();
    clear(&dx, BACK);
    dx.draw_graph_f(10.0, 4.0, &graph, false).unwrap();
    assert_drawn(&dx, Rect::new(10, 4, 30, 14), |x, y| (x, y));
    dx.end().unwrap();
}

#[test]
fn 回転と反転() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 20, 10);
    clear(&dx, BACK);
    // (x, y)を(100 - y, x)に移す。画面では時計回りに90度回る。
    let rotation = MatrixD::new([
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [100.0, 0.0, 0.0, 1.0],
    ]);
    dx.set_transform_to_2d(rotation).unwrap();
    dx.draw_graph(30, 40, &graph, false).unwrap();
    // 変換後のXは50から60、Yは30から50。
    assert_drawn(&dx, Rect::new(50, 30, 60, 50), |x, y| (y, 9 - x));

    // 裏返しになっても描く。
    clear(&dx, BACK);
    dx.set_transform_to_2d(scaling(-1.0, 1.0) * translation(100.0, 0.0))
        .unwrap();
    dx.draw_graph(30, 40, &graph, false).unwrap();
    assert_drawn(&dx, Rect::new(50, 40, 70, 50), |x, y| (19 - x, y));
    dx.end().unwrap();
}

#[test]
fn 遠近のある変形() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 32, 16);
    clear(&dx, BACK);
    // 変換後の座標は、w = 1 + x / 64 + y / 32として、(4x / w, 6y / w)。
    let mut matrix = scaling(4.0, 6.0);
    matrix.m[0][3] = 1.0 / 64.0;
    matrix.m[1][3] = 1.0 / 32.0;
    dx.set_transform_to_2d(matrix).unwrap();
    dx.draw_graph(0, 0, &graph, false).unwrap();
    let image = screen(&dx);
    let (mut drawn, mut skipped) = (0, 0);
    for screen_y in 0..image.height {
        for screen_x in 0..image.width {
            // 画素の中心を逆に変換する。x = wX / 4、y = wY / 6をwの式に代入して解く。
            let (sx, sy) = (f64::from(screen_x) + 0.5, f64::from(screen_y) + 0.5);
            let rest = 1.0 - sx / 256.0 - sy / 192.0;
            let (x, y) = (sx / 4.0 / rest, sy / 6.0 / rest);
            // 画像の画素の境目に近ければ、丸めによって隣の画素になりうる。頂点は1/256画素に丸められ、
            // この変形では画像の0.003画素ほどの差になる。
            let near_edge = |value: f64| (value - value.round()).abs() < 0.01;
            if near_edge(x) || near_edge(y) {
                skipped += 1;
                continue;
            }
            let inside = rest > 0.0 && x < 32.0 && y < 16.0;
            let expected = if inside {
                drawn += 1;
                pattern(x as u32, y as u32)
            } else {
                BACK
            };
            assert_eq!(
                image.pixel(screen_x, screen_y),
                expected,
                "画素({screen_x}, {screen_y})"
            );
        }
    }
    // 比べた画素が、十分にある。
    assert!(drawn > 2000, "{drawn}");
    assert!(skipped < image.width * image.height / 20, "{skipped}");
    dx.end().unwrap();
}

#[test]
fn z座標の成分は使わない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 20, 10);
    for z in [0.0, 10.0, -5.0] {
        clear(&dx, BACK);
        let mut matrix = scaling(2.0, 2.0);
        matrix.m[2] = [100.0, 200.0, z, 3.0];
        for row in [0, 1, 3] {
            matrix.m[row][2] = z;
        }
        dx.set_transform_to_2d(matrix).unwrap();
        dx.draw_graph(1, 2, &graph, false).unwrap();
        assert_drawn(&dx, Rect::new(2, 4, 42, 24), |x, y| (x / 2, y / 2));
    }
    dx.end().unwrap();
}

#[test]
fn 描いた後に行列を変えても描いたものは変わらない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 20, 10);
    clear(&dx, BACK);
    // 画面を読まずに、行列だけを1つの成分ずつ変えて続けて描く。
    let mut matrices = vec![Matrix::IDENTITY; 3];
    matrices[1].m[3][0] = 100.0;
    matrices[2].m[3][1] = 100.0;
    dx.reset_transform_to_2d();
    for matrix in matrices {
        dx.set_transform_to_2d(matrix).unwrap();
        dx.draw_graph(0, 0, &graph, false).unwrap();
    }
    dx.reset_transform_to_2d();
    dx.draw_graph(100, 100, &graph, false).unwrap();
    assert_pixels(&screen(&dx), |x, y| {
        if x % 100 < 20 && x < 200 && y % 100 < 10 && y < 200 {
            pattern(x % 100, y % 100)
        } else {
            BACK
        }
    });
    dx.end().unwrap();
}

#[test]
fn 描く範囲と塗りつぶしは変換しない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 20, 10);
    clear(&dx, BACK);
    dx.set_transform_to_2d(scaling(2.0, 2.0)).unwrap();
    dx.set_draw_area(Rect::new(10, 6, 30, 16));
    dx.draw_graph(0, 0, &graph, false).unwrap();
    assert_drawn(&dx, Rect::new(10, 6, 30, 16), |x, y| {
        ((x + 10) / 2, (y + 6) / 2)
    });
    dx.set_draw_area_full();
    dx.clear_draw_screen().unwrap();
    assert_pixels(&screen(&dx), |_, _| BACK);
    dx.end().unwrap();
}

#[test]
fn 画面の大きさを変えても行列は残る() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 20, 10);
    dx.set_transform_to_2d(scaling(2.0, 2.0)).unwrap();
    dx.set_graph_mode(200, 100).unwrap();
    // 3Dの座標変換を既定に戻しても変わらない。
    dx.set_def_transform_matrix().unwrap();
    clear(&dx, BACK);
    dx.draw_graph(3, 4, &graph, false).unwrap();
    assert_drawn(&dx, Rect::new(6, 8, 46, 28), |x, y| (x / 2, y / 2));
    dx.end().unwrap();
}

#[test]
fn カメラの設定は2d描画に影響しない() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 20, 10);
    clear(&dx, BACK);
    dx.set_camera_position_and_angle(VectorD::new(1.0, 2.0, 3.0), 0.1, 0.2, 0.3)
        .unwrap();
    dx.set_transform_to_world(scaling(3.0, 3.0)).unwrap();
    dx.set_camera_screen_center(0.0, 0.0).unwrap();
    dx.set_draw_3d_scale(2.0).unwrap();
    dx.setup_camera_ortho(10.0).unwrap();
    dx.draw_graph(3, 4, &graph, false).unwrap();
    assert_drawn(&dx, Rect::new(3, 4, 23, 14), |x, y| (x, y));
    dx.end().unwrap();
}

#[test]
fn 設定できない行列() {
    let _lock = common::lock();
    let dx = common::builder().init().unwrap();
    let graph = pattern_graph(&dx, 20, 10);
    clear(&dx, BACK);
    dx.set_transform_to_2d(scaling(2.0, 2.0)).unwrap();
    for (row, column) in [(0, 0), (2, 2), (3, 3)] {
        for value in [f32::NAN, f32::INFINITY] {
            let mut matrix = Matrix::IDENTITY;
            matrix.m[row][column] = value;
            assert!(matches!(
                dx.set_transform_to_2d(matrix),
                Err(Error::Core(CoreError::InvalidArgument {
                    name: "matrix",
                    ..
                }))
            ));
        }
    }
    let mut huge = MatrixD::IDENTITY;
    huge.m[3][0] = 1e39;
    assert_eq!(
        dx.set_transform_to_2d(huge),
        Err(Error::Core(CoreError::NotRepresentable {
            value: "2D描画の変換行列"
        }))
    );
    // 失敗しても、以前の行列が残る。
    dx.draw_graph(0, 0, &graph, false).unwrap();
    assert_drawn(&dx, Rect::new(0, 0, 40, 20), |x, y| (x / 2, y / 2));
    dx.end().unwrap();
}
