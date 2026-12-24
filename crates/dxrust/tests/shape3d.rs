//! 3Dの図形の描画の試験。
//!
//! 期待値は、図形の定義と、原典の頂点の置き方から計算する。頂点の細かい位置は、`shape3d/mesh.rs`の
//! 単体試験で確かめる。

#![cfg(windows)]

mod common;

use common::{
    assert_pixels,
    graph::{Rgba, clear, color, screen},
    scene::{
        HEIGHT,
        WIDTH,
        builder,
        in_polygon,
        ortho,
        painted_bounds,
        set_ortho_camera,
        set_perspective_camera,
        v,
    },
};
use dxrust::{
    BlendMode,
    CmpType,
    CoreError,
    CubeData,
    Culling,
    Dx,
    Error,
    GraphicsError,
    MatrixD,
    Rect,
    Vector,
    VectorD,
    ZBufferBitDepth,
    testing::{Image, read_back_z_buffer},
};

const BACK: Rgba = [9, 8, 7, 255];
const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const WHITE: Rgba = [255; 4];

/// 混ぜた色の誤差の上限。描画する色、アルファ、掛けた2つの値の丸めの誤差は、Direct3D 11の仕様で、それぞれ0.6以下になる。
const BLEND_TOLERANCE: f64 = 2.4;

/// 塗りつぶすかを受け取って、`center`を中心に図形を描く関数。
type Draw = fn(&Dx, VectorD, Rgba, bool) -> Result<(), Error>;

/// 塗りつぶすか線で描くかを選べる、すべての図形。幅と高さと奥行きは、10から20。
const SOLIDS: [(&str, Draw); 7] = [
    ("triangle", |dx, center, rgba, fill| {
        dx.draw_triangle_3d(
            center + v(-10.0, 8.0, 0.0),
            center + v(10.0, 8.0, 0.0),
            center + v(0.0, -12.0, 0.0),
            color(rgba),
            fill,
        )
    }),
    ("cube", |dx, center, rgba, fill| {
        dx.draw_cube_3d(
            center - v(10.0, 8.0, 5.0),
            center + v(10.0, 8.0, 5.0),
            color(rgba),
            fill,
        )
    }),
    ("sphere", |dx, center, rgba, fill| {
        dx.draw_sphere_3d(center, 10.2, 3, color(rgba), fill)
    }),
    ("capsule", |dx, center, rgba, fill| {
        let half = v(6.0, 3.0, 2.0);
        dx.draw_capsule_3d(center - half, center + half, 5.2, 3, color(rgba), fill)
    }),
    ("cylinder", |dx, center, rgba, fill| {
        let half = v(6.0, 3.0, 4.0);
        dx.draw_cylinder_3d(center - half, center + half, 7.2, 3, color(rgba), fill)
    }),
    ("tube", |dx, center, rgba, fill| {
        let half = v(2.0, 3.0, 6.0);
        dx.draw_tube_3d(
            center - half,
            center + half,
            (4.2, 9.2),
            3,
            color(rgba),
            fill,
        )
    }),
    ("cone", |dx, center, rgba, fill| {
        let half = v(6.0, 3.0, 4.0);
        dx.draw_cone_3d(center - half, center + half, 9.2, 3, color(rgba), fill)
    }),
];

/// 点と線を加えた、すべての描画の関数。
fn all_shapes() -> Vec<(&'static str, Draw)> {
    let mut shapes = SOLIDS.to_vec();
    shapes.push(("pixel", |dx, center, rgba, _| {
        dx.draw_pixel_3d(center, color(rgba))
    }));
    shapes.push(("line", |dx, center, rgba, _| {
        let half = v(10.0, 5.0, 3.0);
        dx.draw_line_3d(center - half, center + half, color(rgba))
    }));
    shapes.push(("cube_set", |dx, center, rgba, fill| {
        let cube = CubeData {
            pos1: center - v(10.0, 8.0, 5.0),
            pos2: center + v(10.0, 8.0, 5.0),
            color: color(rgba).into(),
        };
        dx.draw_cube_set_3d(&[cube], fill)
    }));
    shapes
}

/// 32ビットの小数のZバッファを、手前を優先して使う設定にする。
fn use_z_buffer(dx: &Dx) {
    dx.set_use_z_buffer_3d(true);
    dx.set_write_z_buffer_3d(true);
}

/// 画面を消してから描き、結果を返す。
#[track_caller]
fn render(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

/// Zバッファの値を、`set_ortho_camera`のカメラのZ座標にして返す。
fn depths(dx: &Dx) -> Vec<f32> {
    read_back_z_buffer(dx)
        .unwrap()
        .unwrap()
        .into_iter()
        .map(|bits| f32::from_bits(bits) * 100.0)
        .collect()
}

/// 画面の座標の多角形の内側だけが塗られていることを確かめる。
#[track_caller]
fn assert_polygon(image: &Image, points: &[(f64, f64)]) {
    assert_pixels(
        image,
        |x, y| {
            if in_polygon(points, x, y) { RED } else { BACK }
        },
    );
}

#[track_caller]
fn assert_invalid(result: Result<(), Error>, name: &str) {
    assert!(
        matches!(&result, Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) if *actual == name),
        "{name}: {result:?}"
    );
}

#[test]
fn 点を描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let only = |image: &Image, positions: &[(u32, u32)]| {
        assert_pixels(image, |x, y| {
            if positions.contains(&(x, y)) {
                RED
            } else {
                BACK
            }
        });
    };
    set_ortho_camera(&dx);
    let image = render(&dx, || {
        dx.draw_pixel_3d(ortho(5.5, 7.5, 1.0), color(RED))?;
        // `f32`でも描ける。
        dx.draw_pixel_3d(Vector::new(0.5, -0.5, 1.0), color(RED))
    });
    only(&image, &[(5, 7), (32, 24)]);

    // 大きさは、奥行きによらず1画素になる。視点より後ろの点は描かない。
    set_perspective_camera(&dx, 1.0, 1000.0);
    let image = render(&dx, || {
        // 画面の座標は、`(32 + 24 * x / z, 24 - 24 * y / z)`になる。
        dx.draw_pixel_3d(v(8.5 / 24.0 * 2.0, 0.5 / 24.0 * 2.0, 2.0), color(RED))?;
        dx.draw_pixel_3d(v(-8.5 * 25.0, 0.5 * 25.0, 600.0), color(RED))?;
        dx.draw_pixel_3d(v(0.0, 0.0, -10.0), color(RED))
    });
    only(&image, &[(40, 23), (23, 23)]);
    dx.end().unwrap();
}

#[test]
fn 線を描く() {
    let _lock = common::lock();
    let dx = builder()
        .z_buffer_bit_depth(ZBufferBitDepth::Bit32)
        .init()
        .unwrap();
    set_ortho_camera(&dx);
    // 終点の画素は描かない。Direct3Dの仕様では、画素の中心から縦と横の差の和が0.5未満の範囲を出る画素を描く。
    // 計算の誤差で結果が変わらないように、中心ちょうどではなく、始点の側に0.2ずらした点で終わらせる。
    let image = render(&dx, || {
        dx.draw_line_3d(ortho(3.3, 4.5, 1.0), ortho(10.3, 4.5, 1.0), color(RED))?;
        dx.draw_line_3d(ortho(20.5, 30.7, 1.0), ortho(20.5, 25.7, 9.0), color(GREEN))?;
        dx.draw_line_3d(ortho(40.3, 10.3, 1.0), ortho(45.3, 15.3, 1.0), color(WHITE))
    });
    assert_pixels(&image, |x, y| match (x, y) {
        (3..10, 4) => RED,
        (20, 26..=30) => GREEN,
        (40..45, _) if y == x - 30 => WHITE,
        _ => BACK,
    });

    // 奥行きも、線に沿って変わる。
    use_z_buffer(&dx);
    render(&dx, || {
        dx.draw_line_3d(ortho(0.5, 4.5, 10.0), ortho(50.5, 4.5, 60.0), color(RED))
    });
    let depths = depths(&dx);
    for x in [0, 10, 49] {
        let depth = depths[(4 * WIDTH + x) as usize];
        assert!((depth - 10.0 - x as f32).abs() < 1e-3, "{x} {depth}");
    }
    dx.end().unwrap();
}

#[test]
fn 三角形を描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let corners = [(5.0, 6.2), (50.0, 10.2), (20.0, 40.2)];
    let [a, b, c] = corners.map(|(x, y)| ortho(x, y, 5.0));
    let image = render(&dx, || dx.draw_triangle_3d(a, b, c, color(RED), true));
    assert_polygon(&image, &corners);

    // 線だけなら、3つの辺を1つずつ描くのと同じになる。
    let lines = render(&dx, || {
        dx.draw_line_3d(a, b, color(RED))?;
        dx.draw_line_3d(b, c, color(RED))?;
        dx.draw_line_3d(c, a, color(RED))
    });
    let image = render(&dx, || dx.draw_triangle_3d(a, b, c, color(RED), false));
    assert_eq!(image, lines);
    assert!(painted_bounds(&image, BACK).is_some());

    // 裏向きの塗りつぶしだけを、描かないようにできる。
    dx.set_use_back_culling(Culling::Left);
    let image = render(&dx, || dx.draw_triangle_3d(a, b, c, color(RED), true));
    assert_polygon(&image, &corners);
    let image = render(&dx, || dx.draw_triangle_3d(a, c, b, color(RED), true));
    assert_eq!(painted_bounds(&image, BACK), None);
    let image = render(&dx, || dx.draw_triangle_3d(a, c, b, color(RED), false));
    assert!(painted_bounds(&image, BACK).is_some());
    dx.end().unwrap();
}

#[test]
fn 直方体を描く() {
    let _lock = common::lock();
    let dx = builder()
        .z_buffer_bit_depth(ZBufferBitDepth::Bit32)
        .init()
        .unwrap();
    set_ortho_camera(&dx);
    use_z_buffer(&dx);
    let (low, high) = (v(-20.0, -9.0, 10.0), v(12.0, 15.0, 30.0));
    let inside = |x: u32, y: u32| (12..44).contains(&x) && (9..33).contains(&y);
    // どの2つの向かい合う頂点を、どちらの順で渡しても、同じ直方体になる。
    for bits in 0..8 {
        let select = |bit, a, b| if bits & bit == 0 { a } else { b };
        let pos1 = v(
            select(1, low.x, high.x),
            select(2, low.y, high.y),
            select(4, low.z, high.z),
        );
        let pos2 = low + high - pos1;
        for (culling, depth) in [(Culling::Left, 10.0), (Culling::Right, 30.0)] {
            dx.set_use_back_culling(culling);
            let image = render(&dx, || dx.draw_cube_3d(pos1, pos2, color(RED), true));
            assert_pixels(&image, |x, y| if inside(x, y) { RED } else { BACK });
            // 表の面は、カメラに近い側にある。
            for (i, actual) in depths(&dx).into_iter().enumerate() {
                let (x, y) = (i as u32 % WIDTH, i as u32 / WIDTH);
                let expected = if inside(x, y) { depth } else { 100.0 };
                assert!((actual - expected).abs() < 1e-3, "({x}, {y}) {actual}");
            }
        }
    }
    dx.end().unwrap();
}

#[test]
fn 直方体の線は12本の辺になる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    // 奥行きが分かるように、斜めから見る。
    set_ortho_camera(&dx);
    dx.set_camera_position_and_target_up_vec_y(v(-30.0, 20.0, -40.0), v(0.0, 0.0, 0.0))
        .unwrap();
    let (low, high) = (v(-9.0, -8.0, -7.0), v(11.0, 10.0, 6.0));
    let expected = render(&dx, || {
        for (y, z) in [
            (low.y, low.z),
            (low.y, high.z),
            (high.y, low.z),
            (high.y, high.z),
        ] {
            dx.draw_line_3d(v(low.x, y, z), v(high.x, y, z), color(RED))?;
        }
        for (x, z) in [
            (low.x, low.z),
            (low.x, high.z),
            (high.x, low.z),
            (high.x, high.z),
        ] {
            dx.draw_line_3d(v(x, low.y, z), v(x, high.y, z), color(RED))?;
        }
        for (x, y) in [
            (low.x, low.y),
            (low.x, high.y),
            (high.x, low.y),
            (high.x, high.y),
        ] {
            dx.draw_line_3d(v(x, y, low.z), v(x, y, high.z), color(RED))?;
        }
        Ok(())
    });
    let image = render(&dx, || dx.draw_cube_3d(low, high, color(RED), false));
    assert_eq!(image, expected);
    assert!(painted_bounds(&image, BACK).is_some());
    dx.end().unwrap();
}

#[test]
fn 直方体をまとめて描く() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx.set_draw_blend_mode(BlendMode::Alpha, 200);
    let cube = |x: f32, y: f32, rgba| CubeData {
        pos1: Vector::new(x, y, 5.0),
        pos2: Vector::new(x + 14.0, y + 9.0, 20.0),
        color: color(rgba).into(),
    };
    // 重なる直方体も、渡した順に描く。
    let cubes = [
        cube(-20.0, -10.0, [255, 0, 0, 100]),
        cube(-12.0, -5.0, [0, 255, 0, 200]),
        cube(3.0, 3.0, [0, 0, 255, 255]),
    ];
    for fill in [true, false] {
        let expected = render(&dx, || {
            for cube in cubes {
                dx.draw_cube_3d(cube.pos1, cube.pos2, cube.color, fill)?;
            }
            Ok(())
        });
        let image = render(&dx, || dx.draw_cube_set_3d(&cubes, fill));
        assert_eq!(image, expected, "{fill}");
        let bounds = painted_bounds(&image, BACK);
        if fill {
            assert_eq!(bounds, Some(Rect::new(12, 12, 49, 34)));
        } else {
            assert!(bounds.is_some());
        }
    }

    let image = render(&dx, || dx.draw_cube_set_3d::<f32>(&[], true));
    assert_eq!(painted_bounds(&image, BACK), None);
    // 1つでも正しくなければ、何も描かない。
    clear(&dx, BACK);
    for bad in [
        CubeData {
            pos1: Vector::new(f32::NAN, 0.0, 0.0),
            ..cubes[0]
        },
        CubeData {
            pos2: Vector::new(0.0, f32::INFINITY, 0.0),
            ..cubes[0]
        },
    ] {
        assert_invalid(dx.draw_cube_set_3d(&[cubes[0], bad], true), "cubes");
    }
    assert_eq!(painted_bounds(&screen(&dx), BACK), None);
    dx.end().unwrap();
}

#[test]
fn 曲面を持つ図形の輪郭と奥行き() {
    let _lock = common::lock();
    let dx = builder()
        .z_buffer_bit_depth(ZBufferBitDepth::Bit32)
        .init()
        .unwrap();
    set_ortho_camera(&dx);
    use_z_buffer(&dx);
    let center = (32.0, 24.0);
    // 中心から左右と上下に離れた、ひし形の頂点。
    let diamond = |x: f64, y: f64| {
        [
            (center.0 - x, center.1),
            (center.0, center.1 - y),
            (center.0 + x, center.1),
            (center.0, center.1 + y),
        ]
    };
    let front = v(0.0, 0.0, 10.0);
    let back = v(0.0, 0.0, 40.0);
    let red = color(RED);
    // 画面の中心の画素の、最も手前のZ座標。画素の中心は、軸から右下に半画素ずれている。
    let center_depth = |dx: &Dx| depths(dx)[(24 * WIDTH + 32) as usize];
    let near = |actual: f32, expected: f64| {
        assert!(
            (f64::from(actual) - expected).abs() < 1e-3,
            "{actual} {expected}"
        );
    };

    // `div_num`が0の球は、正八面体になる。
    let image = render(&dx, || {
        dx.draw_sphere_3d(v(0.0, 0.0, 30.0), 15.2, 0, red, true)
    });
    assert_polygon(&image, &diamond(15.2, 15.2));
    near(center_depth(&dx), 30.0 - 15.2 + 1.0);

    // 軸の向きから見た円柱、管、円錐は、4つの頂点を持つ輪になる。
    let image = render(&dx, || dx.draw_cylinder_3d(front, back, 15.2, 0, red, true));
    assert_polygon(&image, &diamond(15.2, 15.2));
    near(center_depth(&dx), 10.0);

    let image = render(&dx, || dx.draw_cylinder_3d(back, front, 15.2, 0, red, true));
    assert_polygon(&image, &diamond(15.2, 15.2));
    near(center_depth(&dx), 10.0);

    // 半径の順序によらず、大きい方が外側になる。
    for radii in [(6.2, 15.2), (15.2, 6.2)] {
        let image = render(&dx, || dx.draw_tube_3d(front, back, radii, 0, red, true));
        assert_pixels(&image, |x, y| {
            let inner = in_polygon(&diamond(6.2, 6.2), x, y);
            if in_polygon(&diamond(15.2, 15.2), x, y) && !inner {
                RED
            } else {
                BACK
            }
        });
        // 穴の横の、輪の部分。
        near(depths(&dx)[(24 * WIDTH + 42) as usize], 10.0);
    }

    // 円錐の頂点を手前に置くと、中心が手前になる。奥に置くと、底が手前になる。
    let image = render(&dx, || dx.draw_cone_3d(front, back, 15.2, 0, red, true));
    assert_polygon(&image, &diamond(15.2, 15.2));
    near(center_depth(&dx), 10.0 + 30.0 * 1.0 / 15.2);
    let image = render(&dx, || dx.draw_cone_3d(back, front, 15.2, 0, red, true));
    assert_polygon(&image, &diamond(15.2, 15.2));
    near(center_depth(&dx), 10.0);

    // 横から見た円柱と管は長方形、円錐は三角形、カプセルは半球の付いた長方形になる。
    let (left, right) = (v(-15.2, 0.0, 30.0), v(12.2, 0.0, 30.0));
    let rectangle = [(16.8, 14.8), (44.2, 14.8), (44.2, 33.2), (16.8, 33.2)];
    let image = render(&dx, || dx.draw_cylinder_3d(left, right, 9.2, 0, red, true));
    assert_polygon(&image, &rectangle);
    near(center_depth(&dx), 30.0 - 9.2 + 0.5);
    let image = render(&dx, || {
        dx.draw_tube_3d(left, right, (3.0, 9.2), 0, red, true)
    });
    assert_polygon(&image, &rectangle);
    near(center_depth(&dx), 30.0 - 9.2 + 0.5);
    let image = render(&dx, || dx.draw_cone_3d(right, left, 9.2, 0, red, true));
    assert_polygon(&image, &[(44.2, 24.0), (16.8, 14.8), (16.8, 33.2)]);
    let image = render(&dx, || dx.draw_capsule_3d(left, right, 9.2, 0, red, true));
    let bend = 9.2 * 0.5_f64.sqrt();
    assert_polygon(
        &image,
        &[
            (16.8 - 9.2, 24.0),
            (16.8 - bend, 24.0 - bend),
            (16.8, 14.8),
            (44.2, 14.8),
            (44.2 + bend, 24.0 - bend),
            (44.2 + 9.2, 24.0),
            (44.2 + bend, 24.0 + bend),
            (44.2, 33.2),
            (16.8, 33.2),
            (16.8 - bend, 24.0 + bend),
        ],
    );
    near(center_depth(&dx), 30.0 - 9.2 + 0.5);
    dx.end().unwrap();
}

#[test]
fn 曲面を分ける細かさを指定する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let red = color(RED);
    let (front, back) = (v(0.0, 0.0, 10.0), v(0.0, 0.0, 40.0));
    // 軸の周りは`div_num + 4`個に分ける。最初の頂点は、X軸と軸の外積の向きにある。
    let ring = |num: u32, radius: f64| -> Vec<(f64, f64)> {
        (0..num)
            .map(|i| {
                let (sin, cos) = (std::f64::consts::TAU / f64::from(num) * f64::from(i)).sin_cos();
                // 軸が手前を向くので、最初の頂点は画面の上の向きにある。
                (32.0 + radius * sin, 24.0 - radius * cos)
            })
            .collect()
    };
    for div_num in [2_u8, 7] {
        let polygon = ring(u32::from(div_num) + 4, 20.3);
        let image = render(&dx, || {
            dx.draw_cylinder_3d(front, back, 20.3, div_num, red, true)
        });
        assert_polygon(&image, &polygon);
        let image = render(&dx, || {
            dx.draw_cone_3d(front, back, 20.3, div_num, red, true)
        });
        assert_polygon(&image, &polygon);
        let image = render(&dx, || {
            dx.draw_tube_3d(front, back, (0.0, 20.3), div_num, red, true)
        });
        assert_polygon(&image, &polygon);
    }

    // 上限の細かさでは、球とカプセルの輪郭は、ほぼ円になる。
    let near_circle = |image: &Image, half: f64| {
        assert_pixels(image, |x, y| {
            let x = (f64::from(x) + 0.5 - 32.0).abs();
            let distance = (x - half).max(0.0).hypot(f64::from(y) + 0.5 - 24.0);
            // 折れ線と円の差は、半径の約1万分の1。
            assert!((distance - 20.3).abs() > 0.002);
            if distance < 20.3 { RED } else { BACK }
        });
    };
    let center = v(0.0, 0.0, 40.0);
    let image = render(&dx, || dx.draw_sphere_3d(center, 20.3, u8::MAX, red, true));
    near_circle(&image, 0.0);
    let half = v(7.0, 0.0, 0.0);
    let image = render(&dx, || {
        dx.draw_capsule_3d(center - half, center + half, 20.3, u8::MAX, red, true)
    });
    near_circle(&image, 7.0);
    // 両端が同じ座標のカプセルは、球になる。
    let image = render(&dx, || {
        dx.draw_capsule_3d(center, center, 20.3, u8::MAX, red, true)
    });
    near_circle(&image, 0.0);
    dx.end().unwrap();
}

/// `lines`を1つずつ描いたものと、`draw`で線だけを描いたものが、同じになることを確かめる。
#[track_caller]
fn assert_lines(dx: &Dx, lines: &[(VectorD, VectorD)], draw: impl FnOnce() -> Result<(), Error>) {
    let expected = render(dx, || {
        for &(start, end) in lines {
            dx.draw_line_3d(start, end, color(RED))?;
        }
        Ok(())
    });
    let actual = render(dx, draw);
    // 線の始点と終点の選び方によって、端の画素だけが変わる。頂点には、ほかの線も集まるため、違いは残らない。
    assert_eq!(actual, expected);
    assert!(painted_bounds(&actual, BACK).is_some());
}

#[test]
fn 曲面を持つ図形の線() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx.set_camera_position_and_target_up_vec_y(v(-30.0, 20.0, -40.0), v(0.0, 0.0, 0.0))
        .unwrap();
    let red = color(RED);
    // Y軸の周りの輪の、4つの頂点。
    let ring = |y: f64, radius: f64| {
        [
            v(0.0, y, -radius),
            v(-radius, y, 0.0),
            v(0.0, y, radius),
            v(radius, y, 0.0),
        ]
    };
    let around = |ring: [VectorD; 4]| (0..4).map(move |i| (ring[i], ring[(i + 1) % 4]));
    let between = |a: [VectorD; 4], b: [VectorD; 4]| a.into_iter().zip(b);
    let pole = |y: f64| [v(0.0, y, 0.0); 4];

    let equator = ring(0.0, 14.0);
    let mut sphere: Vec<_> = between(pole(14.0), equator).collect();
    sphere.extend(between(equator, pole(-14.0)));
    sphere.extend(around(equator));
    assert_lines(&dx, &sphere, || {
        dx.draw_sphere_3d(v(0.0, 0.0, 0.0), 14.0, 0, red, false)
    });

    let (top, bottom) = (v(0.0, 11.0, 0.0), v(0.0, -9.0, 0.0));
    let (upper, lower) = (ring(11.0, 8.0), ring(-9.0, 8.0));
    let mut cylinder: Vec<_> = between(upper, lower).collect();
    cylinder.extend(around(upper).chain(around(lower)));
    assert_lines(&dx, &cylinder, || {
        dx.draw_cylinder_3d(top, bottom, 8.0, 0, red, false)
    });

    let (inner_upper, inner_lower) = (ring(11.0, 5.0), ring(-9.0, 5.0));
    let mut tube = cylinder.clone();
    tube.extend(between(inner_upper, inner_lower));
    tube.extend(around(inner_upper).chain(around(inner_lower)));
    tube.extend(between(upper, inner_upper).chain(between(lower, inner_lower)));
    assert_lines(&dx, &tube, || {
        dx.draw_tube_3d(top, bottom, (5.0, 8.0), 0, red, false)
    });

    let mut cone: Vec<_> = between(pole(11.0), lower).collect();
    cone.extend(around(lower));
    assert_lines(&dx, &cone, || {
        dx.draw_cone_3d(top, bottom, 8.0, 0, red, false)
    });

    let bend = 8.0 * 0.5_f64.sqrt();
    let (upper_bend, lower_bend) = (ring(11.0 + bend, bend), ring(-9.0 - bend, bend));
    let mut capsule = cylinder;
    capsule.extend(between(pole(19.0), upper_bend).chain(between(upper_bend, upper)));
    capsule.extend(between(lower, lower_bend).chain(between(lower_bend, pole(-17.0))));
    capsule.extend(around(upper_bend).chain(around(lower_bend)));
    assert_lines(&dx, &capsule, || {
        dx.draw_capsule_3d(top, bottom, 8.0, 0, red, false)
    });
    dx.end().unwrap();
}

#[test]
fn 大きさのない図形は描かない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let (a, b) = (v(-10.0, -5.0, 10.0), v(10.0, 5.0, 20.0));
    let red = color(RED);
    for fill in [true, false] {
        let image = render(&dx, || {
            for radius in [0.0, -5.0] {
                dx.draw_sphere_3d(a, radius, 3, red, fill)?;
                dx.draw_capsule_3d(a, b, radius, 3, red, fill)?;
                dx.draw_cylinder_3d(a, b, radius, 3, red, fill)?;
                dx.draw_cone_3d(a, b, radius, 3, red, fill)?;
                dx.draw_tube_3d(a, b, (radius, 0.0), 3, red, fill)?;
                dx.draw_tube_3d(a, b, (-3.0, radius), 3, red, fill)?;
            }
            dx.draw_cylinder_3d(a, a, 5.0, 3, red, fill)?;
            dx.draw_tube_3d(a, a, (3.0, 5.0), 3, red, fill)?;
            dx.draw_cone_3d(a, a, 5.0, 3, red, fill)
        });
        assert_eq!(painted_bounds(&image, BACK), None, "{fill}");
    }
    // 管の負の半径は、0とみなす。
    let expected = render(&dx, || dx.draw_tube_3d(a, b, (0.0, 5.0), 3, red, true));
    assert!(painted_bounds(&expected, BACK).is_some());
    let image = render(&dx, || dx.draw_tube_3d(a, b, (-9.0, 5.0), 3, red, true));
    assert_eq!(image, expected);
    dx.end().unwrap();
}

#[test]
fn 色と不透明度の設定に従う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    // 裏の面を除くと、画面の中心の画素は、どの図形でも1回だけ描く。
    dx.set_use_back_culling(Culling::Left);
    let center = v(0.5, -0.5, 30.0);
    let rgba = [200, 100, 50, 128];
    for (name, draw) in all_shapes() {
        // 管は穴が中心にあるため、中心より上の画素を調べる。
        let pixel = |dx: &Dx| {
            let image = render(dx, || draw(dx, center, rgba, true));
            if name == "tube" {
                image.pixel(32, 24 - 6)
            } else {
                image.pixel(32, 24)
            }
        };
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
        assert_eq!(pixel(&dx), rgba, "{name}: 混ぜずに、アルファも書き込む");

        dx.set_draw_bright(100, 200, 51);
        assert_eq!(
            pixel(&dx),
            [(200 * 100 / 255) as u8, (100 * 200 / 255) as u8, 10, 128],
            "{name}: 輝度を掛ける"
        );
        dx.set_draw_bright(255, 255, 255);

        // `set_use_no_blend_mode_param`を使うと、混ぜずに書き込むアルファに、`param`を掛ける。
        dx.set_use_no_blend_mode_param(true);
        dx.set_draw_blend_mode(BlendMode::NoBlend, 200);
        let alpha = (128 * 200 / 255) as u8;
        assert_eq!(pixel(&dx), [200, 100, 50, alpha], "{name}: paramを掛ける");
        dx.set_use_no_blend_mode_param(false);

        // 足す色と、アルファテスト。
        dx.set_draw_add_color(10, -20, 30);
        assert_eq!(pixel(&dx), [210, 80, 80, 128], "{name}: 色を足す");
        dx.set_draw_add_color(0, 0, 0);
        dx.set_draw_alpha_test(Some((CmpType::Greater, 128)));
        assert_eq!(pixel(&dx), BACK, "{name}: アルファテストで描かない");
        dx.set_draw_alpha_test(Some((CmpType::Greater, 127)));
        assert_eq!(pixel(&dx), rgba, "{name}: アルファテストで描く");
        dx.set_draw_alpha_test(None);

        // 不透明度は、1回だけ掛ける。
        dx.set_draw_blend_mode(BlendMode::Alpha, 128);
        let alpha = f64::from(128 * 128 / 255) / 255.0;
        let actual = pixel(&dx);
        for (channel, back) in BACK.into_iter().enumerate().take(3) {
            let expected = f64::from(rgba[channel]) * alpha + f64::from(back) * (1.0 - alpha);
            assert!(
                (f64::from(actual[channel]) - expected).abs() < BLEND_TOLERANCE,
                "{name}: {actual:?} {channel} {expected}"
            );
        }

        // 色を反転するブレンドモードでは、色を反転してから混ぜる。
        dx.set_draw_blend_mode(BlendMode::InvSrc, 255);
        let actual = pixel(&dx);
        let alpha = 128.0 / 255.0;
        for (channel, back) in BACK.into_iter().enumerate().take(3) {
            let color = 255.0 - f64::from(rgba[channel]);
            let expected = color * alpha + f64::from(back) * (1.0 - alpha);
            assert!(
                (f64::from(actual[channel]) - expected).abs() < BLEND_TOLERANCE,
                "{name}: {actual:?} {channel} {expected}"
            );
        }
    }
    // 画像の色を無視する設定は、図形の色を変えない。
    dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
    dx.set_ignore_draw_graph_color(true);
    let image = render(&dx, || SOLIDS[1].1(&dx, center, rgba, true));
    assert_eq!(image.pixel(32, 24), rgba);
    dx.end().unwrap();
}

#[test]
fn ワールド行列とフォグの設定に従う() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    let center = v(-3.0, 2.0, 30.0);
    let moved = v(8.0, -4.0, 20.0);
    for (name, draw) in all_shapes() {
        for fill in [true, false] {
            dx.set_transform_to_world(MatrixD::IDENTITY).unwrap();
            let expected = render(&dx, || draw(&dx, center + moved, WHITE, fill));
            assert!(painted_bounds(&expected, BACK).is_some(), "{name}");
            dx.set_transform_to_world(MatrixD::translation(moved))
                .unwrap();
            let image = render(&dx, || draw(&dx, center, WHITE, fill));
            assert_eq!(image, expected, "{name} {fill}");

            // すべてが、フォグの終わりより奥にある。
            dx.set_fog_enable(true);
            dx.set_fog_color(10, 20, 30);
            dx.set_fog_start_end(0.0, 30.0).unwrap();
            let image = render(&dx, || draw(&dx, center, WHITE, fill));
            assert_pixels(&image, |x, y| match expected.pixel(x, y) {
                WHITE => [10, 20, 30, 255],
                _ => BACK,
            });
            dx.set_fog_enable(false);

            // 高さによるフォグは、ワールド行列で変換した後の高さで決まる。上へ動かすと、フォグがかからない。
            dx.set_vertical_fog_enable(true);
            dx.set_vertical_fog_color(40, 50, 60);
            dx.set_vertical_fog_start_end(1001.0, 1000.0).unwrap();
            let up = v(0.0, 2000.0, 0.0);
            let low = render(&dx, || draw(&dx, center, WHITE, fill));
            set_ortho_camera(&dx);
            dx.set_camera_position_and_target_up_vec_y(up, up + v(0.0, 0.0, 1.0))
                .unwrap();
            dx.set_transform_to_world(MatrixD::translation(moved + up))
                .unwrap();
            let high = render(&dx, || draw(&dx, center, WHITE, fill));
            set_ortho_camera(&dx);
            for (image, fogged) in [(&low, true), (&high, false)] {
                assert_pixels(image, |x, y| match expected.pixel(x, y) {
                    WHITE if fogged => [40, 50, 60, 255],
                    WHITE => WHITE,
                    _ => BACK,
                });
            }
            dx.set_vertical_fog_enable(false);
        }
    }
    dx.end().unwrap();
}

#[test]
fn 原点から遠くても位置がずれない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    // `f32`では、隣の値との間隔が1024以上になる座標。
    let far = v(1.0e10, -2.0e10, 3.0e10);
    // 遠い座標の`f64`で正確に表せるように、小数の部分は2の累乗の和にする。
    let center = v(0.25, 0.125, 30.0);
    for (name, draw) in all_shapes() {
        for fill in [true, false] {
            set_ortho_camera(&dx);
            let expected = render(&dx, || draw(&dx, center, RED, fill));
            assert!(painted_bounds(&expected, BACK).is_some(), "{name}");

            dx.set_camera_position_and_target_up_vec_y(far, far + v(0.0, 0.0, 1.0))
                .unwrap();
            let image = render(&dx, || draw(&dx, far + center, RED, fill));
            let different = (image.pixels.iter().zip(&expected.pixels))
                .filter(|(a, b)| a != b)
                .count();
            // `f64`でも、10の10乗の座標では約4e-6の誤差が残るため、辺が画素の中心を通る場合だけは変わりうる。
            // 線は、多くの画素の中心の近くを通る。
            let limit = if fill { 0 } else { 2 };
            assert!(different <= limit, "{name} {fill} {different}");

            // ワールド行列で遠くへ動かしても同じになる。
            dx.set_transform_to_world(MatrixD::translation(far))
                .unwrap();
            let image = render(&dx, || draw(&dx, center, RED, fill));
            dx.set_transform_to_world(MatrixD::IDENTITY).unwrap();
            let different = (image.pixels.iter().zip(&expected.pixels))
                .filter(|(a, b)| a != b)
                .count();
            assert!(different <= limit, "{name} {fill} {different}");
        }
    }
    dx.end().unwrap();
}

#[test]
fn 高さは高さによるフォグを使うときだけ範囲を調べる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    for far in [v(1e39, 0.0, 0.0), v(0.0, 1e39, 0.0)] {
        dx.set_camera_position_and_target_and_up_vec(far, far + v(0.0, 0.0, 1.0), v(0.0, 1.0, 0.0))
            .unwrap();
        let position = far + v(0.0, 0.0, 10.0);
        let image = render(&dx, || dx.draw_pixel_3d(position, color(RED)));
        assert!(painted_bounds(&image, BACK).is_some());

        dx.set_vertical_fog_enable(true);
        let result = dx.draw_pixel_3d(position, color(RED));
        if far.y == 0.0 {
            result.unwrap();
        } else {
            assert_invalid(result, "position");
        }
        dx.set_vertical_fog_enable(false);
    }
    dx.end().unwrap();
}

#[test]
fn 正しくない値を拒む() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    clear(&dx, BACK);
    let ok = v(0.0, 0.0, 10.0);
    let end = v(5.0, 5.0, 10.0);
    let red = color(RED);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for bad in [v(bad, 0.0, 0.0), v(0.0, bad, 0.0), v(0.0, 0.0, bad)] {
            assert_invalid(dx.draw_pixel_3d(bad, red), "position");
            assert_invalid(dx.draw_line_3d(bad, ok, red), "pos1");
            assert_invalid(dx.draw_line_3d(ok, bad, red), "pos2");
            for fill in [true, false] {
                assert_invalid(dx.draw_triangle_3d(bad, ok, ok, red, fill), "pos1");
                assert_invalid(dx.draw_triangle_3d(ok, bad, ok, red, fill), "pos2");
                assert_invalid(dx.draw_triangle_3d(ok, ok, bad, red, fill), "pos3");
                assert_invalid(dx.draw_cube_3d(bad, ok, red, fill), "pos1");
                assert_invalid(dx.draw_cube_3d(ok, bad, red, fill), "pos2");
                assert_invalid(dx.draw_sphere_3d(bad, 1.0, 0, red, fill), "center");
                assert_invalid(dx.draw_capsule_3d(bad, ok, 1.0, 0, red, fill), "pos1");
                assert_invalid(dx.draw_capsule_3d(ok, bad, 1.0, 0, red, fill), "pos2");
                assert_invalid(dx.draw_cylinder_3d(bad, ok, 1.0, 0, red, fill), "pos1");
                assert_invalid(dx.draw_cylinder_3d(ok, bad, 1.0, 0, red, fill), "pos2");
                assert_invalid(dx.draw_tube_3d(bad, ok, (1.0, 2.0), 0, red, fill), "pos1");
                assert_invalid(dx.draw_tube_3d(ok, bad, (1.0, 2.0), 0, red, fill), "pos2");
                assert_invalid(dx.draw_cone_3d(bad, ok, 1.0, 0, red, fill), "top");
                assert_invalid(dx.draw_cone_3d(ok, bad, 1.0, 0, red, fill), "bottom");
            }
        }
        assert_invalid(dx.draw_sphere_3d(ok, bad, 0, red, true), "radius");
        assert_invalid(dx.draw_capsule_3d(ok, end, bad, 0, red, true), "radius");
        assert_invalid(dx.draw_cylinder_3d(ok, end, bad, 0, red, true), "radius");
        assert_invalid(dx.draw_cone_3d(ok, end, bad, 0, red, true), "radius");
        assert_invalid(dx.draw_tube_3d(ok, end, (bad, 1.0), 0, red, true), "radii");
        assert_invalid(dx.draw_tube_3d(ok, end, (1.0, bad), 0, red, true), "radii");
    }

    // カメラから見た位置が、`f32`で表せる範囲を超える。
    let too_far = v(0.0, 1e39, 10.0);
    assert_invalid(dx.draw_pixel_3d(too_far, red), "position");
    assert_invalid(dx.draw_line_3d(ok, too_far, red), "pos1, pos2");
    for fill in [true, false] {
        let triangle = dx.draw_triangle_3d(ok, end, too_far, red, fill);
        assert_invalid(triangle, "pos1, pos2, pos3");
        assert_invalid(dx.draw_cube_3d(ok, too_far, red, fill), "pos1, pos2");
        let cubes = [end, too_far].map(|pos2| CubeData {
            pos1: ok,
            pos2,
            color: red.into(),
        });
        assert_invalid(dx.draw_cube_set_3d(&cubes, fill), "cubes");
        let sphere = dx.draw_sphere_3d(ok, 1e39, 0, red, fill);
        assert_invalid(sphere, "center, radius");
        let capsule = dx.draw_capsule_3d(ok, too_far, 1.0, 0, red, fill);
        assert_invalid(capsule, "pos1, pos2, radius");
        let cylinder = dx.draw_cylinder_3d(ok, too_far, 1.0, 0, red, fill);
        assert_invalid(cylinder, "pos1, pos2, radius");
        let tube = dx.draw_tube_3d(ok, too_far, (1.0, 2.0), 0, red, fill);
        assert_invalid(tube, "pos1, pos2, radii");
        let cone = dx.draw_cone_3d(ok, too_far, 1.0, 0, red, fill);
        assert_invalid(cone, "top, bottom, radius");
    }
    // 2点の間の長さを表せない。
    let far = v(1.7e308, 1.7e308, 0.0);
    assert_invalid(
        dx.draw_capsule_3d(far, -far, 1.0, 0, red, true),
        "pos1, pos2",
    );
    assert_invalid(
        dx.draw_cylinder_3d(far, -far, 1.0, 0, red, true),
        "pos1, pos2",
    );
    assert_invalid(
        dx.draw_tube_3d(far, -far, (1.0, 2.0), 0, red, true),
        "pos1, pos2",
    );
    assert_invalid(dx.draw_cone_3d(far, -far, 1.0, 0, red, true), "top, bottom");
    assert_eq!(painted_bounds(&screen(&dx), BACK), None);

    // 映る範囲より、はるかに大きな図形も描ける。
    let image = render(&dx, || {
        dx.draw_cube_3d(v(-1e6, -1e6, 5.0), v(1e6, 1e6, 1e6), red, true)
    });
    assert_eq!(
        painted_bounds(&image, BACK),
        Some(Rect::new(0, 0, WIDTH as i32, HEIGHT as i32))
    );
    dx.end().unwrap();

    let dx = common::builder().not_draw(true).init().unwrap();
    for (name, draw) in all_shapes() {
        assert_eq!(
            draw(&dx, ok, RED, true),
            Err(Error::Graphics(GraphicsError::Disabled)),
            "{name}"
        );
    }
}
