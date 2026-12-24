//! 線、箱、円、楕円、三角形、四角形、角の丸い四角形、点の描画の試験。
//!
//! 縁を滑らかにしない図形は、すべての画素が完全に一致することを確かめる。
//!
//! 縁を滑らかにする図形の縁の画素には、誤差を許す。上限は、Direct3D 11の仕様から決めた。
//!
//! - 頂点の座標は1/256画素の単位に丸めるため、縁までの距離に、縦と横を合わせて最大で約0.003の誤差がある。
//! - 線形補間の割合も1/256の単位になり、丸めの誤差は1つの方向に最大で1/512、2つの方向で約0.004になる。
//! - 実数から8ビットへの変換の誤差は、0.6までである。
//!
//! 合計で不透明度の誤差は0.01に満たない。色の差が200以下なら、画素の誤差は200 * 0.01 + 0.6より小さく、
//! 整数では2になる。縁のかからない画素は、完全に一致する必要がある。

#![cfg(windows)]

mod common;

use std::collections::BTreeSet;

use common::{
    assert_pixels,
    graph::{Rgba, alpha_graph, clear, color, screen},
};
use dxrust::{
    Blend,
    BlendDesc,
    BlendMode,
    BlendOp,
    CmpType,
    ColorU8,
    CoreError,
    CustomBlend,
    DrawScreen,
    Dx,
    Error,
    GraphOptions,
    GraphicsError,
    LineData,
    MatrixD,
    MultiSample,
    PointData,
    Rect,
    RectData,
    ScreenOptions,
    ShapeStyle::{self, Fill, Line},
    VectorD,
    testing::{Image, read_back_graph},
};

const BACK: Rgba = [9, 8, 7, 6];
const INK: Rgba = [200, 150, 100, 255];

type Point = (i32, i32);
type Pixels = BTreeSet<Point>;

fn ink() -> ColorU8 {
    color(INK)
}

/// `BACK`で塗った画面に`draw`で描く。
fn drawn(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

/// `inside`が`true`になる画素だけに、`INK`で描かれていることを確かめる。
#[track_caller]
fn assert_drawn(
    dx: &Dx,
    draw: impl FnOnce() -> Result<(), Error>,
    inside: impl Fn(i32, i32) -> bool,
) {
    let image = drawn(dx, draw);
    assert_pixels(&image, |x, y| {
        if inside(x as i32, y as i32) {
            INK
        } else {
            BACK
        }
    });
}

#[track_caller]
fn assert_drawn_pixels(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>, pixels: &Pixels) {
    assert_drawn(dx, draw, |x, y| pixels.contains(&(x, y)));
}

#[track_caller]
fn assert_nothing(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) {
    assert_drawn(dx, draw, |_, _| false);
}

/// `#`の画素に描かれていることを確かめる。`picture`の左上は、`(left, top)`の画素。
#[track_caller]
fn assert_picture(
    dx: &Dx,
    (left, top): Point,
    picture: &[&str],
    draw: impl FnOnce() -> Result<(), Error>,
) {
    let pixels = picture
        .iter()
        .enumerate()
        .flat_map(|(y, row)| {
            row.char_indices()
                .filter(|&(_, c)| c == '#')
                .map(move |(x, _)| (left + x as i32, top + y as i32))
        })
        .collect();
    assert_drawn_pixels(dx, draw, &pixels);
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}

/// 終点の画素を除いた線の画素。Direct3Dの仕様では、画素の中心を囲むひし形を出る画素になる。
///
/// 長い方の向きに1つ進むごとに、最も近い画素を選ぶことに当たる。ちょうど中間になる線には使えない。
fn line((x1, y1): Point, (x2, y2): Point) -> Pixels {
    let (dx, dy) = (x2 - x1, y2 - y1);
    let count = dx.abs().max(dy.abs());
    (0..count)
        .map(|i| {
            let at = |start: i32, delta: i32| {
                let value = f64::from(delta) * f64::from(i) / f64::from(count);
                assert!((value.fract().abs() - 0.5).abs() > 1e-6, "ちょうど中間");
                start + value.round() as i32
            };
            (at(x1, dx), at(y1, dy))
        })
        .collect()
}

fn lines(points: &[Point]) -> Pixels {
    (0..points.len())
        .flat_map(|i| line(points[i], points[(i + 1) % points.len()]))
        .collect()
}

#[test]
fn 線は始点から終点の手前まで描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    let start = (12, 10);
    let ends = [
        // 右、左、下、上、斜め。
        (19, 10),
        (5, 10),
        (12, 17),
        (12, 3),
        (18, 16),
        (6, 16),
        (18, 4),
        (6, 4),
        // 横に長い線と縦に長い線。
        (19, 13),
        (5, 13),
        (19, 7),
        (5, 7),
        (15, 19),
        (9, 19),
        (15, 1),
        (9, 1),
        // 長さが1の線。
        (13, 10),
        (12, 9),
        (13, 11),
    ];
    for end in ends {
        let expected = line(start, end);
        assert!(expected.contains(&start) && !expected.contains(&end));
        for thickness in [0, 1] {
            assert_drawn_pixels(
                &dx,
                || dx.draw_line(start, end, ink(), thickness),
                &expected,
            );
        }
    }
    for thickness in [0, 1, 2, 5] {
        assert_nothing(&dx, || dx.draw_line(start, start, ink(), thickness));
    }
    // 画面の端をまたぐ線。
    assert_drawn(
        &dx,
        || dx.draw_line((-5, 0), (40, 0), ink(), 1),
        |_, y| y == 0,
    );
    assert_drawn(
        &dx,
        || dx.draw_line((31, 30), (31, -3), ink(), 1),
        |x, _| x == 31,
    );
    assert_nothing(&dx, || dx.draw_line((-1, -5), (-1, 40), ink(), 1));
    assert_nothing(&dx, || dx.draw_line((-5, 24), (40, 24), ink(), 1));
}

/// サンプルが4つの描画先でも、線は1画素を単位に描き、縁に中間の色ができない。
#[test]
fn マルチサンプルの描画先でも線の画素は変わらない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            alpha_channel: true,
            multi_sample: MultiSample {
                samples: 4,
                quality: 0,
            },
            ..Default::default()
        }),
        ..Default::default()
    };
    let graph = dx.make_graph_with_options(32, 24, &options).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    let start = (12, 10);
    for end in [(19, 10), (12, 3), (18, 16), (5, 13), (15, 1), (9, 19)] {
        let expected = line(start, end);
        clear(&dx, BACK);
        dx.draw_line(start, end, ink(), 1).unwrap();
        assert_pixels(&read_back_graph(&dx, &graph, 0).unwrap(), |x, y| {
            if expected.contains(&(x as i32, y as i32)) {
                INK
            } else {
                BACK
            }
        });
    }
}

#[test]
fn 太い線は線の画素を中心にする() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    // 太さごとの、線の画素から見た範囲。
    for (thickness, range) in [(2, -1..=0), (3, -1..=1), (4, -2..=1), (5, -2..=2)] {
        for (start, end) in [((8, 12), (20, 12)), ((20, 12), (8, 12))] {
            assert_drawn(
                &dx,
                || dx.draw_line(start, end, ink(), thickness),
                |x, y| (8..20).contains(&x) && range.contains(&(y - 12)),
            );
        }
        for (start, end) in [((9, 4), (9, 17)), ((9, 17), (9, 4))] {
            assert_drawn(
                &dx,
                || dx.draw_line(start, end, ink(), thickness),
                |x, y| (4..17).contains(&y) && range.contains(&(x - 9)),
            );
        }
        // 傾いた線は、画素の中心が、2点を結ぶ線から太さの半分までの範囲に入る画素を描く。
        for (start, end) in [((4, 3), (22, 12)), ((11, 19), (12, 5))] {
            let [x1, y1, x2, y2] = [start.0, start.1, end.0, end.1].map(f64::from);
            let (vx, vy) = (x2 - x1, y2 - y1);
            let length = vx.hypot(vy);
            assert_drawn(
                &dx,
                || dx.draw_line(start, end, ink(), thickness),
                |x, y| {
                    let (px, py) = (f64::from(x) + 0.5 - x1, f64::from(y) + 0.5 - y1);
                    let along = (px * vx + py * vy) / length;
                    let across = (px * vy - py * vx).abs() / length;
                    let inside = (0.0..length).contains(&along);
                    let margin = across - f64::from(thickness) / 2.0;
                    assert!(!inside || margin.abs() > 0.005, "ちょうど辺の上");
                    inside && margin < 0.0
                },
            );
        }
    }
}

#[test]
fn 矩形を塗りつぶす() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    for area in [
        rect(5, 4, 20, 11),
        rect(20, 4, 5, 11),
        rect(5, 11, 20, 4),
        rect(20, 11, 5, 4),
    ] {
        assert_drawn(
            &dx,
            || dx.draw_box(area, ink(), Fill),
            |x, y| (5..20).contains(&x) && (4..11).contains(&y),
        );
    }
    assert_drawn(
        &dx,
        || dx.draw_box(rect(7, 8, 8, 9), ink(), Fill),
        |x, y| (x, y) == (7, 8),
    );
    for style in [Fill, Line(1), Line(4)] {
        assert_nothing(&dx, || dx.draw_box(rect(5, 4, 5, 11), ink(), style));
        assert_nothing(&dx, || dx.draw_box(rect(5, 4, 20, 4), ink(), style));
        assert_nothing(&dx, || dx.draw_box(rect(40, 4, 60, 9), ink(), style));
    }
    assert_drawn(
        &dx,
        || dx.draw_box(rect(i32::MIN, i32::MIN, 3, i32::MAX), ink(), Fill),
        |x, _| x < 3,
    );
}

#[test]
fn 矩形の枠を描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    // 太さごとの、縁から外側と内側に広がる画素の数。
    for (thickness, outside, inside) in [
        (0, 0, 1),
        (1, 0, 1),
        (2, 0, 2),
        (3, 1, 2),
        (4, 1, 3),
        (5, 2, 3),
        // 中を埋める。
        (6, 2, 4),
        (9, 4, 5),
    ] {
        for area in [rect(8, 7, 21, 15), rect(21, 15, 8, 7)] {
            assert_drawn(
                &dx,
                || dx.draw_box(area, ink(), Line(thickness)),
                |x, y| {
                    let within = |grow: i32| {
                        (8 - grow..21 + grow).contains(&x) && (7 - grow..15 + grow).contains(&y)
                    };
                    within(outside) && !within(-inside)
                },
            );
        }
    }
    assert_drawn(
        &dx,
        || dx.draw_box(rect(8, 7, 21, 15), ink(), Line(u32::MAX)),
        |_, _| true,
    );
    // 線が重ならないので、半透明でも濃さがそろう。
    dx.set_draw_blend_mode(BlendMode::Add, 255);
    let image = drawn(&dx, || {
        dx.draw_box(rect(8, 7, 11, 9), color([10, 20, 30, 0xff]), Line(1))
    });
    assert_pixels(&image, |x, y| {
        if (8..11).contains(&x) && (7..9).contains(&y) {
            [19, 28, 37, 255]
        } else {
            BACK
        }
    });
}

/// 原典の円の計算(ブレゼンハムのアルゴリズム)で、行ごとの線の画素のうち、中心から最も近いものと
/// 遠いものまでの距離を返す。
fn circle_rows(r: i32) -> Vec<(i32, i32)> {
    let mut rows = vec![(i32::MAX, 0); r as usize + 1];
    let (mut dx, mut dy, mut f) = (r, 0, -2 * r + 3);
    while dy == 0 || dx >= dy {
        for (x, y) in [(dx, dy), (dy, dx)] {
            let row = &mut rows[y as usize];
            *row = (row.0.min(x), row.1.max(x));
        }
        if f >= 0 {
            dx -= 1;
            f -= 4 * dx;
        }
        dy += 1;
        f += 4 * dy + 2;
    }
    rows
}

#[test]
fn 円は原典と同じ画素を描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(64, 48).init().unwrap();
    for (center, r) in [
        ((30, 20), 0),
        ((30, 20), 1),
        ((30, 20), 2),
        ((30, 20), 3),
        ((30, 20), 7),
        ((30, 20), 16),
        // 画面の端をまたぐ。
        ((3, 2), 20),
        ((-10, 60), 33),
    ] {
        let rows = circle_rows(r);
        let row = |x: i32, y: i32| {
            let row = rows.get((y - center.1).unsigned_abs() as usize)?;
            Some(((x - center.0).abs(), *row))
        };
        assert_drawn(
            &dx,
            || dx.draw_circle(center, r, ink(), Fill),
            |x, y| row(x, y).is_some_and(|(x, (_, far))| x <= far),
        );
        for thickness in [0, 1] {
            assert_drawn(
                &dx,
                || dx.draw_circle(center, r, ink(), Line(thickness)),
                |x, y| row(x, y).is_some_and(|(x, (near, far))| (near..=far).contains(&x)),
            );
        }
    }
    for style in [Fill, Line(1), Line(9)] {
        assert_nothing(&dx, || dx.draw_circle((30, 20), -1, ink(), style));
        assert_nothing(&dx, || dx.draw_circle((30, 20), i32::MIN, ink(), style));
        assert_nothing(&dx, || dx.draw_circle((90, 20), 15, ink(), style));
    }
}

#[test]
fn 太い円の線は外側と内側に広がる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(64, 48).init().unwrap();
    let r = 12;
    // 太さごとの、外側の円と、内側の円の半径。
    for (thickness, outer, inner) in [
        (2, 13, 12),
        (3, 13, 11),
        (4, 14, 11),
        (5, 14, 10),
        (23, 23, 1),
        (24, 24, 1),
        (25, 24, 0),
        (26, 25, 0),
    ] {
        let (outer, inner) = (circle_rows(outer), circle_rows(inner));
        assert_drawn(
            &dx,
            || dx.draw_circle((30, 24), r, ink(), Line(thickness)),
            |x, y| {
                let (x, y) = ((x - 30).abs(), (y - 24).unsigned_abs() as usize);
                let near = inner.get(y).map_or(0, |row| row.0);
                outer.get(y).is_some_and(|row| (near..=row.1).contains(&x))
            },
        );
    }
}

/// 楕円に入る画素。画素の中心から、横か縦に半画素だけ中心に近い点が楕円の内側にあれば入る。
///
/// 1/4の項を除いて、原典の円の計算と同じ境目にする。
fn in_oval(x: i32, y: i32, (a, b): Point) -> bool {
    let [x, y, a, b] = [x.abs(), y.abs(), a, b].map(i64::from);
    let limit = a * a * b * b;
    b * b * (x * x - x) + a * a * y * y < limit || b * b * x * x + a * a * (y * y - y) < limit
}

#[test]
fn 楕円を描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(64, 48).init().unwrap();
    let center = (31, 22);
    for radius in [(1, 1), (1, 6), (6, 1), (20, 9), (7, 18), (12, 12)] {
        let inside = |x: i32, y: i32| in_oval(x - center.0, y - center.1, radius);
        assert_drawn(&dx, || dx.draw_oval(center, radius, ink(), Fill), inside);
        // 線は、上下左右のどれかが外側にある画素になる。
        assert_drawn(
            &dx,
            || dx.draw_oval(center, radius, ink(), Line(1)),
            |x, y| {
                inside(x, y)
                    && !(inside(x - 1, y)
                        && inside(x + 1, y)
                        && inside(x, y - 1)
                        && inside(x, y + 1))
            },
        );
    }
    // 太さ3の線は、外側に1、内側に1だけ広がる。
    let (outer, inner) = ((21, 10), (19, 8));
    assert_drawn(
        &dx,
        || dx.draw_oval(center, (20, 9), ink(), Line(3)),
        |x, y| {
            let (x, y) = (x - center.0, y - center.1);
            let hole = in_oval(x, y, inner)
                && [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .all(|(dx, dy)| in_oval(x + dx, y + dy, inner));
            in_oval(x, y, outer) && !hole
        },
    );
    // 半径が等しければ、円と同じになる。
    for style in [Fill, Line(1), Line(4)] {
        let circle = drawn(&dx, || dx.draw_circle(center, 13, ink(), style));
        let oval = drawn(&dx, || dx.draw_oval(center, (13, 13), ink(), style));
        assert_pixels(&oval, |x, y| circle.pixel(x, y));
        for radius in [(0, 5), (5, 0), (-3, 5), (5, i32::MIN)] {
            assert_nothing(&dx, || dx.draw_oval(center, radius, ink(), style));
        }
    }
}

#[test]
fn 矩形に収まる楕円を描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    #[rustfmt::skip]
    let cases: [(Point, &[&str], &[&str]); 7] = [
        ((1, 1), &["#"], &["#"]),
        ((2, 2), &["##", "##"], &["##", "##"]),
        ((1, 4), &["#", "#", "#", "#"], &["#", "#", "#", "#"]),
        (
            (5, 5),
            &[".###.", "#####", "#####", "#####", ".###."],
            &[".###.", "#...#", "#...#", "#...#", ".###."],
        ),
        (
            (6, 6),
            &["..##..", ".####.", "######", "######", ".####.", "..##.."],
            &["..##..", ".#..#.", "#....#", "#....#", ".#..#.", "..##.."],
        ),
        (
            (8, 4),
            &["..####..", "########", "########", "..####.."],
            &["..####..", "##....##", "##....##", "..####.."],
        ),
        (
            (4, 1),
            &["####"],
            &["####"],
        ),
    ];
    let (left, top) = (9, 6);
    for ((width, height), fill, line) in cases {
        let area = rect(left, top, left + width, top + height);
        assert_picture(&dx, (left, top), fill, || {
            dx.draw_oval_rect(area, ink(), true)
        });
        assert_picture(&dx, (left, top), line, || {
            dx.draw_oval_rect(area, ink(), false)
        });
    }
    // 幅と高さが奇数なら、中心と半径で指定した楕円と同じになる。
    for (fill, style) in [(true, Fill), (false, Line(1))] {
        let oval = drawn(&dx, || dx.draw_oval((14, 11), (12, 7), ink(), style));
        let in_rect = drawn(&dx, || dx.draw_oval_rect(rect(2, 4, 27, 19), ink(), fill));
        assert_pixels(&in_rect, |x, y| oval.pixel(x, y));
        for empty in [
            rect(9, 9, 9, 12),
            rect(9, 9, 12, 9),
            rect(12, 9, 9, 12),
            rect(9, 12, 12, 9),
        ] {
            assert_nothing(&dx, || dx.draw_oval_rect(empty, ink(), fill));
        }
    }
}

#[test]
fn 角の丸い四角形を描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    let (left, top) = (9, 6);
    #[rustfmt::skip]
    let cases: [(Point, &[&str], &[&str]); 4] = [
        // 半径が1なら、角の1画素だけを除く。
        (
            (1, 1),
            &[".#######.", "#########", "#########", "#########", ".#######."],
            &[".#######.", "#.......#", "#.......#", "#.......#", ".#######."],
        ),
        (
            (4, 3),
            // 縦の半径は、高さの半分の2になる。
            &["..#####..", ".#######.", "#########", ".#######.", "..#####.."],
            &["..#####..", ".#.....#.", "#.......#", ".#.....#.", "..#####.."],
        ),
        (
            (-5, 0),
            &[".#######.", "#########", "#########", "#########", ".#######."],
            &[".#######.", "#.......#", "#.......#", "#.......#", ".#######."],
        ),
        (
            (2, 2),
            &[".#######.", "#########", "#########", "#########", ".#######."],
            &[".#######.", "#.......#", "#.......#", "#.......#", ".#######."],
        ),
    ];
    for (radius, fill, line) in cases {
        for area in [
            rect(left, top, left + 9, top + 5),
            rect(left + 9, top, left, top + 5),
            rect(left, top + 5, left + 9, top),
        ] {
            assert_picture(&dx, (left, top), fill, || {
                dx.draw_round_rect(area, radius, ink(), true)
            });
            assert_picture(&dx, (left, top), line, || {
                dx.draw_round_rect(area, radius, ink(), false)
            });
        }
    }
    let fill = [
        "..######..",
        ".########.",
        "##########",
        "##########",
        "##########",
        "##########",
        ".########.",
        "..######..",
    ];
    let line = [
        "..######..",
        ".#......#.",
        "#........#",
        "#........#",
        "#........#",
        "#........#",
        ".#......#.",
        "..######..",
    ];
    let area = rect(left, top, left + 10, top + 8);
    assert_picture(&dx, (left, top), &fill, || {
        dx.draw_round_rect(area, (3, 3), ink(), true)
    });
    assert_picture(&dx, (left, top), &line, || {
        dx.draw_round_rect(area, (3, 3), ink(), false)
    });
    for fill in [true, false] {
        // 半径が大きければ、矩形に収まる楕円と同じになる。
        let oval = drawn(&dx, || dx.draw_oval_rect(area, ink(), fill));
        let round = drawn(&dx, || {
            dx.draw_round_rect(area, (i32::MAX, 99), ink(), fill)
        });
        assert_pixels(&round, |x, y| oval.pixel(x, y));
        for empty in [rect(9, 6, 9, 11), rect(9, 6, 18, 6)] {
            assert_nothing(&dx, || dx.draw_round_rect(empty, (2, 2), ink(), fill));
        }
    }
}

/// 画素の中心が三角形に入るか。中心が辺の上にないことを確かめる。
fn in_triangle((x, y): Point, points: [Point; 3]) -> bool {
    let sides = [0, 1, 2].map(|i| {
        let (a, b) = (points[i], points[(i + 1) % 3]);
        // 2倍して、画素の中心を整数にする。
        let (x, y) = (2 * x + 1, 2 * y + 1);
        ((b.0 - a.0) * (y - 2 * a.1) - (b.1 - a.1) * (x - 2 * a.0)).signum()
    });
    let outside = sides.contains(&1) && sides.contains(&-1);
    assert!(outside || !sides.contains(&0), "({x}, {y})が辺の上にある");
    !outside
}

#[test]
fn 三角形を描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    let [a, b, c] = [(16, 1), (28, 19), (3, 11)];
    for points in [[a, b, c], [b, a, c], [c, b, a]] {
        assert_drawn(
            &dx,
            || dx.draw_triangle(points, ink(), true),
            |x, y| in_triangle((x, y), points),
        );
        assert_drawn_pixels(
            &dx,
            || dx.draw_triangle(points, ink(), false),
            &lines(&points),
        );
    }
    // 画素の中心を通る辺では、上か左の辺の画素だけを描く。
    let (left, top) = (4, 5);
    let half: Pixels = (0..6)
        .flat_map(|y| (0..6 - y).map(move |x| (left + x, top + y)))
        .collect();
    let with_diagonal = |x: i32, y: i32| {
        let (x, y) = (x - left, y - top);
        x < 6 && y < 6 && x + y >= 5
    };
    assert_drawn(
        &dx,
        || dx.draw_triangle([(4, 5), (10, 5), (4, 11)], ink(), true),
        |x, y| half.contains(&(x, y)) && !with_diagonal(x, y),
    );
    assert_drawn(
        &dx,
        || dx.draw_triangle([(10, 5), (10, 11), (4, 11)], ink(), true),
        with_diagonal,
    );
    // 面積がなければ、塗る画素はない。
    assert_nothing(&dx, || {
        dx.draw_triangle([(4, 4), (9, 9), (14, 14)], ink(), true)
    });
    assert_nothing(&dx, || dx.draw_triangle([(4, 4); 3], ink(), false));
}

#[test]
fn 四角形を描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    let convex = [(2, 2), (27, 8), (27, 20), (10, 22)];
    // へこんだ角が2番目にある。
    let concave = [(3, 3), (17, 11), (27, 0), (15, 22)];
    for points in [convex, concave] {
        let concave = points == concave;
        for shift in 0..4 {
            let mut points = points;
            for reverse in [false, true] {
                if reverse {
                    points.reverse();
                }
                points.rotate_left(shift);
                let position = |point| points.iter().position(|&p| p == point).unwrap();
                // 2つの三角形に分ける対角線の始点。
                let i = if concave { position((17, 11)) } else { 1 };
                let at = |offset: usize| points[(i + offset) % 4];
                assert_drawn(
                    &dx,
                    || dx.draw_quadrangle(points, ink(), true),
                    |x, y| {
                        in_triangle((x, y), [at(0), at(1), at(2)])
                            || in_triangle((x, y), [at(2), at(3), at(0)])
                    },
                );
                assert_drawn_pixels(
                    &dx,
                    || dx.draw_quadrangle(points, ink(), false),
                    &lines(&points),
                );
            }
        }
    }
    // 矩形は、`draw_box`と同じ画素になる。
    assert_drawn(
        &dx,
        || dx.draw_quadrangle([(5, 4), (20, 4), (20, 11), (5, 11)], ink(), true),
        |x, y| (5..20).contains(&x) && (4..11).contains(&y),
    );
    assert_nothing(&dx, || dx.draw_quadrangle([(4, 4); 4], ink(), true));
}

#[test]
fn 点を描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    for position in [(0, 0), (31, 23), (7, 9)] {
        assert_drawn(
            &dx,
            || dx.draw_pixel(position, ink()),
            |x, y| (x, y) == position,
        );
    }
    for position in [(-1, 0), (0, -1), (32, 0), (0, 24), (i32::MIN, i32::MAX)] {
        assert_nothing(&dx, || dx.draw_pixel(position, ink()));
    }
    // 混ぜない設定では、アルファも書き込む。
    let image = drawn(&dx, || dx.draw_pixel((3, 4), color([1, 2, 3, 77])));
    assert_eq!(image.pixel(3, 4), [1, 2, 3, 77]);
}

/// 番号ごとに違う色。
fn numbered(i: i32) -> Rgba {
    [
        (i % 251) as u8,
        (i / 251) as u8,
        (i * 7 % 256) as u8,
        (255 - i % 100) as u8,
    ]
}

#[test]
fn 多くの点と線と矩形をまとめて描く() {
    let _lock = common::lock();
    let (width, height) = (160, 120);
    let dx = common::builder().graph_mode(160, 120).init().unwrap();
    // 1回にまとめる頂点の数の上限(12288)を超える。
    let expected = |x: u32, y: u32| numbered(y as i32 * width + x as i32);
    let positions = (0..width * height).map(|i| ((i % width, i / width), color(numbered(i))));
    let points: Vec<_> = positions
        .clone()
        .map(|(position, color)| PointData { position, color })
        .collect();
    let image = drawn(&dx, || dx.draw_pixel_set(&points));
    assert_pixels(&image, expected);
    let lines: Vec<_> = positions
        .clone()
        .map(|((x, y), color)| LineData {
            start: (x, y),
            end: (x + 1, y),
            color,
        })
        .collect();
    let image = drawn(&dx, || dx.draw_line_set(&lines));
    assert_pixels(&image, expected);
    let boxes: Vec<_> = positions
        .map(|((x, y), color)| RectData {
            // 左右が逆の矩形も混ぜる。
            rect: if x % 2 == 0 {
                rect(x, y, x + 1, y + 1)
            } else {
                rect(x + 1, y + 1, x, y)
            },
            color,
        })
        .collect();
    let image = drawn(&dx, || dx.draw_box_set(&boxes));
    assert_pixels(&image, expected);

    // 1つずつ描いても同じ結果になる。
    let shapes = [
        ((3, 4), (30, 17), [200, 0, 0, 90]),
        ((40, 50), (9, 11), [0, 200, 0, 255]),
        ((100, 5), (100, 90), [0, 0, 200, 128]),
        ((7, 7), (7, 7), [99, 99, 99, 255]),
        ((0, 20), (150, 20), [90, 80, 70, 200]),
    ];
    for mode in [BlendMode::NoBlend, BlendMode::Alpha] {
        dx.set_draw_blend_mode(mode, 200);
        let set = drawn(&dx, || {
            dx.draw_line_set(&shapes.map(|(start, end, ink)| LineData {
                start,
                end,
                color: color(ink),
            }))?;
            dx.draw_box_set(&shapes.map(|((x1, y1), (x2, y2), ink)| RectData {
                rect: rect(x1, y1, x2, y2),
                color: color(ink),
            }))?;
            dx.draw_pixel_set(&shapes.map(|(position, _, ink)| PointData {
                position,
                color: color(ink),
            }))
        });
        let single = drawn(&dx, || {
            for (start, end, ink) in shapes {
                dx.draw_line(start, end, color(ink), 1)?;
            }
            for ((x1, y1), (x2, y2), ink) in shapes {
                dx.draw_box(rect(x1, y1, x2, y2), color(ink), Fill)?;
            }
            shapes
                .iter()
                .try_for_each(|&(position, _, ink)| dx.draw_pixel(position, color(ink)))
        });
        assert_pixels(&set, |x, y| single.pixel(x, y));
        assert!((0..height as u32).any(|y| single.pixel(10, y) != BACK));
    }
    assert_nothing(&dx, || {
        dx.draw_pixel_set(&[])?;
        dx.draw_line_set(&[])?;
        dx.draw_box_set(&[])
    });
}

/// 縁からの距離に対する不透明度。縁を`offset`だけ外側にずらす。
fn ramp(distance: f64, offset: f64) -> f64 {
    (offset - distance + 0.5).clamp(0.0, 1.0)
}

/// 太さが`thickness`の枠の不透明度。線の中心は、縁から半画素だけ内側にある。
fn frame(thickness: f64, fill: impl Fn(f64) -> f64) -> f64 {
    let half = thickness / 2.0;
    fill(half - 0.5) * (1.0 - fill(-half - 0.5))
}

/// 塗りつぶした図形の不透明度`fill(offset)`から、`style`の不透明度を求める。
fn styled(style: ShapeStyle<f32>, fill: impl Fn(f64) -> f64) -> f64 {
    match style {
        Fill => fill(0.0),
        Line(thickness) => frame(f64::from(thickness).max(1.0), fill),
    }
}

/// 画素の中心での不透明度が`opacity`のとおりであることを確かめる。
#[track_caller]
fn assert_smooth(
    dx: &Dx,
    draw: impl FnOnce() -> Result<(), Error>,
    opacity: impl Fn(f64, f64) -> f64,
) {
    let image = drawn(dx, draw);
    let mut edge_num = 0;
    for y in 0..image.height {
        for x in 0..image.width {
            let opacity = opacity(f64::from(x) + 0.5, f64::from(y) + 0.5);
            let actual = image.pixel(x, y);
            // 端に近ければ、丸めの誤差で、縁のかからない画素になりうる。
            if opacity < 1e-9 {
                assert_eq!(actual, BACK, "画素({x}, {y})");
            } else if opacity > 1.0 - 1e-9 {
                assert_eq!(actual, INK, "画素({x}, {y})");
            } else {
                edge_num += 1;
                // アルファは、不透明度を2回掛けるため、誤差が2倍になる。
                let alpha = 255.0 * opacity * opacity + f64::from(BACK[3]) * (1.0 - opacity);
                assert!(
                    (f64::from(actual[3]) - alpha).abs() < 2.0 * 255.0 * 0.01 + 0.6,
                    "画素({x}, {y}): {actual:?}のアルファは{alpha}と違う"
                );
                for i in 0..3 {
                    let [ink, back] = [INK[i], BACK[i]].map(f64::from);
                    let expected = back + (ink - back) * opacity;
                    assert!(
                        (f64::from(actual[i]) - expected).abs() < 200.0 * 0.01 + 0.6,
                        "画素({x}, {y}): {actual:?}の{i}番目は{expected}と違う"
                    );
                }
            }
        }
    }
    assert!(edge_num > 0, "縁の画素がない");
}

#[test]
fn 縁の滑らかな矩形() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    let (min, max) = ((5.25, 4.5), (20.5, 15.75));
    for style in [Fill, Line(1.0), Line(2.5), Line(4.0), Line(13.0)] {
        for (a, b) in [
            (min, max),
            (max, min),
            ((min.0, max.1), (max.0, min.1)),
            ((max.0, min.1), (min.0, max.1)),
        ] {
            assert_smooth(
                &dx,
                || dx.draw_box_aa(a, b, ink(), style),
                |x, y| {
                    let fill = |offset| {
                        ramp(f64::from(min.0) - x, offset)
                            * ramp(x - f64::from(max.0), offset)
                            * ramp(f64::from(min.1) - y, offset)
                            * ramp(y - f64::from(max.1), offset)
                    };
                    match style {
                        // 穴がなくなる太さ。
                        Line(13.0) => fill(6.0),
                        style => styled(style, fill),
                    }
                },
            );
        }
    }
    // 整数の座標では、縁を滑らかにしない矩形と同じになる。
    for (smooth, solid) in [(Fill, Fill), (Line(0.0), Line(1)), (Line(3.0), Line(3))] {
        let expected = drawn(&dx, || dx.draw_box(rect(5, 4, 20, 15), ink(), solid));
        let actual = drawn(&dx, || {
            dx.draw_box_aa((5.0, 4.0), (20.0, 15.0), ink(), smooth)
        });
        assert_pixels(&actual, |x, y| expected.pixel(x, y));
        assert_nothing(&dx, || {
            dx.draw_box_aa((5.0, 4.0), (5.0, 15.0), ink(), smooth)
        });
        assert_nothing(&dx, || {
            dx.draw_box_aa((5.0, 4.0), (20.0, 4.0), ink(), smooth)
        });
    }
    // 線の間の1画素より狭い隙間は、画素が重なる長さの分だけ薄くなる。左の線は5から6まで。
    for (right, columns, gap) in [
        (7.5, [1.0, 1.0, 0.5], 0.5),
        (7.875, [1.0, 1.0, 0.875], 0.875),
    ] {
        assert_smooth(
            &dx,
            || dx.draw_box_aa((5.0, 4.0), (right, 15.0), ink(), Line(1.0)),
            |x, y| {
                let column = x as i32 - 5;
                if !(0..3).contains(&column) || !(4.0..15.0).contains(&y) {
                    return 0.0;
                }
                let is_gap = column == 1 && (5.0..14.0).contains(&y);
                columns[column as usize] * (1.0 - if is_gap { gap } else { 0.0 })
            },
        );
    }
    // 隙間がなければ、全体を塗る。
    let image = drawn(&dx, || {
        dx.draw_box_aa((5.0, 4.0), (7.0, 15.0), ink(), Line(1.0))
    });
    assert_pixels(&image, |x, y| {
        if (5..7).contains(&x) && (4..15).contains(&y) {
            INK
        } else {
            BACK
        }
    });
    // 1画素より細い矩形は、幅の分だけ薄くなる。中心が画素の中心にあれば、1列だけに描く。
    assert_smooth(
        &dx,
        || dx.draw_box_aa((7.375, 4.0), (7.625, 15.0), ink(), Fill),
        |x, y| {
            if x == 7.5 && (4.0..15.0).contains(&y) {
                0.25
            } else {
                0.0
            }
        },
    );
}

#[test]
fn 縁の滑らかな線() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    // 整数の座標の縦と横の線は、縁を滑らかにしない線と同じになる。
    for (start, end) in [((5, 9), (17, 9)), ((17, 9), (5, 9)), ((8, 3), (8, 20))] {
        for (smooth, solid) in [(-3.0, 1), (0.0, 1), (0.5, 1), (1.0, 1), (3.0, 3)] {
            let expected = drawn(&dx, || dx.draw_line(start, end, ink(), solid));
            let float = |(x, y): Point| (x as f32, y as f32);
            let actual = drawn(&dx, || {
                dx.draw_line_aa(float(start), float(end), ink(), smooth)
            });
            // 太い線の、左と上から始まる縁だけが違う。縁の滑らかな線は、始点の画素も含む。
            let shift = i32::from(solid > 1 && start > end);
            let (dx, dy) = if start.0 == end.0 {
                (0, shift)
            } else {
                (shift, 0)
            };
            assert_pixels(&actual, |x, y| {
                let (x, y) = (x as i32 - dx, y as i32 - dy);
                if x < 0 || y < 0 {
                    BACK
                } else {
                    expected.pixel(x as u32, y as u32)
                }
            });
        }
    }
    for (start, end) in [
        ((4.0_f32, 5.0_f32), (26.0_f32, 14.0_f32)),
        ((26.25, 3.5), (11.0, 21.75)),
        ((6.5, 7.25), (22.5, 7.25)),
    ] {
        for thickness in [1.0_f32, 2.5, 6.0] {
            assert_smooth(
                &dx,
                || dx.draw_line_aa(start, end, ink(), thickness),
                |x, y| {
                    // 画素の中心を結ぶ線を、始点の側に半画素ずらす。
                    let [x1, y1, x2, y2] =
                        [start.0, start.1, end.0, end.1].map(|v| f64::from(v) + 0.5);
                    let (vx, vy) = (x2 - x1, y2 - y1);
                    let length = vx.hypot(vy);
                    let along = ((x - x1) * vx + (y - y1) * vy) / length;
                    let across = ((x - x1) * vy - (y - y1) * vx).abs() / length;
                    ramp(across, f64::from(thickness) / 2.0)
                        * ramp(-0.5 - along, 0.0)
                        * ramp(along - (length - 0.5), 0.0)
                },
            );
        }
    }
    assert_nothing(&dx, || dx.draw_line_aa((5.0, 5.0), (5.5, 5.5), ink(), 1.0));
    assert_nothing(&dx, || dx.draw_line_aa((5.0, 5.0), (5.0, 5.0), ink(), 9.0));
}

/// 横と縦の半径に同じ長さを加えると`(x, y)`を通る楕円の、加えた長さ。
fn oval_distance(x: f64, y: f64, (a, b): (f64, f64)) -> f64 {
    let (mut low, mut high) = (-a.min(b), 1000.0);
    for _ in 0..60 {
        let middle = (low + high) / 2.0;
        if (x / (a + middle)).powi(2) + (y / (b + middle)).powi(2) > 1.0 {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

#[test]
fn 縁の滑らかな円と楕円() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(48, 40).init().unwrap();
    for ((cx, cy), (a, b)) in [
        ((23.0_f32, 19.0_f32), (14.0_f32, 14.0_f32)),
        ((20.25, 17.5), (15.5, 15.5)),
        ((22.75, 18.0), (18.0, 9.5)),
        ((22.75, 18.0), (9.5, 16.0)),
    ] {
        for style in [Fill, Line(0.5), Line(1.0), Line(3.5), Line(60.0)] {
            // 上限を超える数は256になる。256個の点を結ぶ直線は、円から0.002画素も離れない。
            let draw = || {
                if a == b {
                    dx.draw_circle_aa((cx, cy), a, 1000, 0.0, ink(), style)
                } else {
                    dx.draw_oval_aa((cx, cy), (a, b), 256, ink(), style)
                }
            };
            let opacity = |x: f64, y: f64, shift: f64| {
                let (x, y) = (x - f64::from(cx) - 0.5, y - f64::from(cy) - 0.5);
                let distance = oval_distance(x, y, (a.into(), b.into())) + shift;
                match style {
                    Fill => ramp(distance, 0.5),
                    Line(60.0) => ramp(distance, 30.0),
                    Line(thickness) => {
                        let half = f64::from(thickness).max(1.0) / 2.0;
                        ramp(distance, half) * (1.0 - ramp(distance, -half))
                    }
                }
            };
            // 楕円では、縁の線が曲がるため、点の間を結ぶ補間の値が、わずかにずれる。
            // 縁からの距離が0.05変わっても縁にかからない画素だけに、完全な一致を求める。
            let image = drawn(&dx, draw);
            for y in 0..image.height {
                for x in 0..image.width {
                    let [opacity, near, far] = [0.0, -0.05, 0.05]
                        .map(|shift| opacity(f64::from(x) + 0.5, f64::from(y) + 0.5, shift));
                    let actual = image.pixel(x, y);
                    if near == far && (opacity == 0.0 || opacity == 1.0) {
                        let expected = if opacity == 0.0 { BACK } else { INK };
                        assert_eq!(
                            actual, expected,
                            "半径({a}, {b})、{style:?}、画素({x}, {y})"
                        );
                        continue;
                    }
                    let expected: [f64; 3] = std::array::from_fn(|i| {
                        let [ink, back] = [INK[i], BACK[i]].map(f64::from);
                        back + (ink - back) * opacity
                    });
                    assert!(
                        (0..3).all(|i| (f64::from(actual[i]) - expected[i]).abs() < 2.6),
                        "半径({a}, {b})、{style:?}、画素({x}, {y}): {actual:?}は{expected:?}と違う"
                    );
                }
            }
        }
    }
    for style in [Fill, Line(1.0), Line(5.0)] {
        assert_nothing(&dx, || {
            dx.draw_circle_aa((20.0, 20.0), -0.5, 64, 0.0, ink(), style)
        });
        assert_nothing(&dx, || {
            dx.draw_oval_aa((20.0, 20.0), (-1.0, 5.0), 64, ink(), style)
        });
        assert_nothing(&dx, || {
            dx.draw_oval_aa((20.0, 20.0), (5.0, -1.0), 64, ink(), style)
        });
    }
    // 半径が0の円は、直径が1画素になる。中心の画素だけに描く。
    let image = drawn(&dx, || {
        dx.draw_circle_aa((20.0, 20.0), 0.0, 64, 0.0, ink(), Fill)
    });
    assert_ne!(image.pixel(20, 20), BACK);
    assert_eq!(image.pixel(22, 20), BACK);
}

#[test]
fn 縁の滑らかな円の点の数と角度で正多角形を描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(48, 40).init().unwrap();
    // 4個の点で、角度が0なら、縁の上の距離が一定なひし形になる。
    assert_smooth(
        &dx,
        || dx.draw_circle_aa((23.0, 19.0), 12.25, 4, 0.0, ink(), Fill),
        |x, y| {
            // 半径に加えた長さが、縁からの距離になる。
            ramp((x - 23.5).abs() + (y - 19.5).abs() - 12.25, 0.5)
        },
    );
    // 45度回すと、辺が縦と横になる。
    assert_smooth(
        &dx,
        || {
            dx.draw_circle_aa(
                (23.0, 19.0),
                12.0,
                4,
                std::f64::consts::FRAC_PI_4,
                ink(),
                Line(2.0),
            )
        },
        |x, y| {
            let distance = (x - 23.5).abs().max((y - 19.5).abs()) * std::f64::consts::SQRT_2 - 12.0;
            ramp(distance, 1.0) * (1.0 - ramp(distance, -1.0))
        },
    );
    // 3個より少なければ、右を向いた三角形になる。
    for posnum in [0, 3] {
        let image = drawn(&dx, || {
            dx.draw_circle_aa((23.0, 19.0), 12.0, posnum, 0.0, ink(), Fill)
        });
        for (x, y, expected) in [
            (33, 19, INK),
            (18, 19, INK),
            (18, 26, INK),
            (18, 12, INK),
            (15, 19, BACK),
            (28, 26, BACK),
            (28, 12, BACK),
        ] {
            assert_eq!(image.pixel(x, y), expected, "({x}, {y})");
        }
    }
    // 角度は時計回り。90度で、下を向く。
    let image = drawn(&dx, || {
        dx.draw_circle_aa(
            (23.0, 19.0),
            12.0,
            3,
            std::f64::consts::FRAC_PI_2,
            ink(),
            Fill,
        )
    });
    assert_eq!(image.pixel(23, 29), INK);
    assert_eq!(image.pixel(23, 10), BACK);
}

/// 辺から外側への距離の最大値。`points`は、画面の上で時計回りに並べる。
fn convex_distance<const N: usize>(points: [(f32, f32); N], x: f64, y: f64) -> f64 {
    (0..N)
        .map(|i| {
            let [(x1, y1), (x2, y2)] =
                [points[i], points[(i + 1) % N]].map(|(x, y)| (f64::from(x), f64::from(y)));
            let (vx, vy) = (x2 - x1, y2 - y1);
            ((x - x1) * vy - (y - y1) * vx) / vx.hypot(vy)
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

/// [`convex_distance`]と同じ。画素の中心が、縁のぼかしの端に近すぎないことを確かめる。
///
/// Direct3Dは頂点を1/256画素に丸めるため、端から約0.003画素までは、縁がかかるかが決まらない。
/// 太さが奇数の線と塗りつぶしでは、端は、縁からの距離が整数に0.5を足した値の位置にある。
fn clear_distance<const N: usize>(points: [(f32, f32); N], x: f64, y: f64) -> f64 {
    let distance = convex_distance(points, x, y);
    let from_end = (distance + 0.5 - (distance + 0.5).round()).abs();
    assert!(
        !(-3.0..=2.0).contains(&distance) || from_end > 0.005,
        "({x}, {y})がぼかしの端にある"
    );
    distance
}

#[test]
fn 縁の滑らかな三角形と四角形() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(48, 40).init().unwrap();
    let triangle = [(21.0, 4.25), (40.5, 30.25), (3.5, 27.5)];
    let [a, b, c] = triangle;
    let quadrangle = [(5.5, 6.25), (38.0, 9.5), (42.5, 29.5), (12.5, 33.75)];
    let [p, q, r, s] = quadrangle;
    for style in [Fill, Line(0.0), Line(1.0), Line(3.0)] {
        for points in [[a, b, c], [c, b, a], [b, c, a]] {
            assert_smooth(
                &dx,
                || dx.draw_triangle_aa(points, ink(), style),
                |x, y| {
                    let distance = clear_distance(triangle, x, y);
                    styled(style, |offset| ramp(distance, offset))
                },
            );
        }
        for points in [[p, q, r, s], [s, r, q, p], [q, r, s, p]] {
            assert_smooth(
                &dx,
                || dx.draw_quadrangle_aa(points, ink(), style),
                |x, y| {
                    let distance = clear_distance(quadrangle, x, y);
                    styled(style, |offset| ramp(distance, offset))
                },
            );
        }
        // へこんだ角が直角の四角形。へこんだ角をはさむ2つの辺では、近い方の縁になる。
        let concave = [(8.0_f64, 4.0_f64), (23.0, 19.0), (38.0, 4.0), (23.0, 37.0)];
        let points = concave.map(|(x, y)| (x as f32, y as f32));
        assert_smooth(
            &dx,
            || dx.draw_quadrangle_aa(points, ink(), style),
            |x, y| {
                let [a, b, c, d] = concave;
                // 辺を延ばした直線から外側への距離。
                let side = |from: (f64, f64), to: (f64, f64)| {
                    let (vx, vy) = (to.0 - from.0, to.1 - from.1);
                    ((x - from.0) * vy - (y - from.1) * vx) / vx.hypot(vy)
                };
                let distance = side(a, b).min(side(b, c)).max(side(c, d)).max(side(d, a));
                styled(style, |offset| ramp(distance, offset))
            },
        );
        // 直角の四角形は、矩形と同じになる。
        let expected = drawn(&dx, || {
            dx.draw_box_aa((5.25, 4.5), (20.5, 15.75), ink(), style)
        });
        let actual = drawn(&dx, || {
            let points = [(5.25, 4.5), (20.5, 4.5), (20.5, 15.75), (5.25, 15.75)];
            dx.draw_quadrangle_aa(points, ink(), style)
        });
        assert_pixels(&actual, |x, y| expected.pixel(x, y));
    }
}

#[test]
fn 細い長方形は四角形でも幅の分だけ薄くなる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    for height in [0.1, 0.6, 0.9] {
        let (top, bottom) = (7.2, 7.2 + height);
        for style in [Fill, Line(1.0), Line(4.0)] {
            let expected = drawn(&dx, || {
                dx.draw_box_aa((4.0, top), (25.0, bottom), ink(), style)
            });
            let actual = drawn(&dx, || {
                let points = [(4.0, top), (25.0, top), (25.0, bottom), (4.0, bottom)];
                dx.draw_quadrangle_aa(points, ink(), style)
            });
            assert_pixels(&actual, |x, y| expected.pixel(x, y));
            assert_ne!(actual.pixel(12, 7), BACK);
        }
    }
}

#[test]
fn 回した長方形と直角三角形の枠は途切れない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(320, 240).init().unwrap();
    let rectangle = [
        (85.62744, 55.434357),
        (257.7623, 108.061264),
        (234.37256, 184.56564),
        (62.237705, 131.93874),
    ];
    let [a, b, c, _] = rectangle;
    let half_ink = ColorU8::new(INK[0], INK[1], INK[2], 128);
    for thickness in [1.0, 3.0] {
        assert_smooth_line(
            &drawn(&dx, || {
                dx.draw_quadrangle_aa(rectangle, half_ink, Line(thickness))
            }),
            |x, y| convex_distance(rectangle, x, y),
            thickness.into(),
        );
        assert_smooth_line(
            &drawn(&dx, || {
                dx.draw_triangle_aa([a, b, c], half_ink, Line(thickness))
            }),
            |x, y| convex_distance([a, b, c], x, y),
            thickness.into(),
        );
    }
}

/// 不透明度が128 / 255の枠の画素を、1回ずつ描いたことを確かめる。`distance`は、縁から外側への距離。
#[track_caller]
fn assert_smooth_line(image: &Image, distance: impl Fn(f64, f64) -> f64, thickness: f64) {
    for y in 0..image.height {
        for x in 0..image.width {
            let distance = distance(f64::from(x) + 0.5, f64::from(y) + 0.5);
            let line = (thickness / 2.0 - (distance + 0.5).abs() + 0.5).clamp(0.0, 1.0);
            let opacity = f64::from((image.pixel(x, y)[0]).saturating_sub(BACK[0]))
                / f64::from(INK[0] - BACK[0]);
            let full = 128.0 / 255.0;
            // 許容誤差の根拠は`assert_smooth`と同じ。
            let error = 0.01 + 0.6 / 191.0;
            assert!(opacity <= full + error, "重なる: 画素({x}, {y})");
            if line == 1.0 {
                assert!((opacity - full).abs() <= error, "抜ける: 画素({x}, {y})");
            }
        }
    }
}

#[test]
fn 辺の途中に角がある四角形の枠は三角形の枠と同じになる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(1280, 720).init().unwrap();
    dx.set_draw_blend_mode(BlendMode::Alpha, 128);
    // 2番目の角は、傾いた辺を3:7に分ける。座標の丸めで、わずかに直線から外れる。
    for (points, thickness) in [
        (
            [
                (346.0, 566.0),
                (402.1, 459.8),
                (533.0, 212.0),
                (1170.3097, 24.705_803),
            ],
            628.6101,
        ),
        (
            [
                (70.0, 241.0),
                (400.300_02, 366.1),
                (1171.0, 658.0),
                (547.26056, 640.674),
            ],
            665.69,
        ),
        (
            [
                (1131.0, 291.0),
                (957.3, 363.6),
                (552.0, 533.0),
                (286.547_03, 28.227_83),
            ],
            593.951_54,
        ),
    ] {
        let [a, _, c, d] = points;
        let expected = drawn(&dx, || {
            dx.draw_triangle_aa([a, c, d], ink(), Line(thickness))
        });
        let actual = drawn(&dx, || {
            dx.draw_quadrangle_aa(points, ink(), Line(thickness))
        });
        assert_pixels(&actual, |x, y| expected.pixel(x, y));
    }
}

#[test]
fn 縁を滑らかにできない三角形と四角形は滑らかにせずに描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(32, 24).init().unwrap();
    let truncated = |(x, y): (f32, f32)| (x as i32, y as i32);
    let triangles = [
        // 一直線に並ぶ、点が重なる、細い。
        [(3.0, 4.0), (9.0, 4.0), (20.0, 4.0)],
        [(3.0, 4.0), (3.0, 4.0), (20.0, 11.0)],
        [(3.9, 4.9), (20.9, 4.2), (3.1, 5.6)],
        // 0に近い方へ切り捨てる。
        [(-0.9, 4.9), (20.9, 4.2), (-0.1, 5.6)],
    ];
    for points in triangles {
        for (style, fill) in [(Fill, true), (Line(1.0), false), (Line(4.0), false)] {
            let expected = drawn(&dx, || dx.draw_triangle(points.map(truncated), ink(), fill));
            let actual = drawn(&dx, || dx.draw_triangle_aa(points, ink(), style));
            assert_pixels(&actual, |x, y| expected.pixel(x, y));
        }
    }
    // 辺が交差する四角形。
    let points = [(3.5, 4.5), (20.5, 15.5), (20.5, 4.5), (3.5, 15.5)];
    // 点が重なる四角形。
    let folded = [(3.5, 4.5), (3.5, 4.5), (20.5, 15.5), (3.5, 15.5)];
    for (style, fill) in [(Fill, true), (Line(1.0), false)] {
        let expected = drawn(&dx, || {
            dx.draw_quadrangle(folded.map(truncated), ink(), fill)
        });
        let actual = drawn(&dx, || dx.draw_quadrangle_aa(folded, ink(), style));
        assert_pixels(&actual, |x, y| expected.pixel(x, y));
    }
    for (style, fill) in [(Fill, true), (Line(1.0), false)] {
        let expected = drawn(&dx, || {
            dx.draw_quadrangle(points.map(truncated), ink(), fill)
        });
        let actual = drawn(&dx, || dx.draw_quadrangle_aa(points, ink(), style));
        assert_pixels(&actual, |x, y| expected.pixel(x, y));
        assert_eq!(expected.pixel(5, 13) == INK, fill);
    }
}

#[test]
fn 短い辺のある四角形の枠は中を塗らない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(48, 40).init().unwrap();
    for width in [1.0, 2.0, 8.0] {
        let points = [
            (23.0 - width / 2.0, 3.0),
            (23.0 + width / 2.0, 3.0),
            (43.0, 34.0),
            (3.0, 34.0),
        ];
        for thickness in [1.0, 3.0, 8.0] {
            assert_smooth(
                &dx,
                || dx.draw_quadrangle_aa(points, ink(), Line(thickness)),
                |x, y| {
                    let distance = convex_distance(points, x, y);
                    frame(thickness.into(), |offset| ramp(distance, offset))
                },
            );
            assert_eq!(screen(&dx).pixel(23, 24), BACK);
        }
    }
}

#[test]
fn 縁の滑らかな角の丸い四角形() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(48, 40).init().unwrap();
    let (min, max) = ((6.25_f32, 5.5_f32), (40.5_f32, 33.75_f32));
    for style in [Fill, Line(1.0), Line(3.0)] {
        for (a, b) in [(min, max), (max, min), ((min.0, max.1), (max.0, min.1))] {
            for posnum in [64, 999] {
                assert_smooth(
                    &dx,
                    || dx.draw_round_rect_aa(a, b, (7.5, 7.5), posnum, ink(), style),
                    |x, y| {
                        // 円弧の半径は、指定した半径より半画素だけ大きい。
                        let radius = 8.0;
                        let axis = |value: f64, min: f32, max: f32| {
                            let center = f64::midpoint(min.into(), max.into());
                            let half = f64::from(max - min) / 2.0 - radius;
                            (value - center).abs() - half
                        };
                        let (x, y) = (axis(x, min.0, max.0), axis(y, min.1, max.1));
                        let distance = if x > 0.0 && y > 0.0 {
                            x.hypot(y) - radius
                        } else {
                            x.max(y) - radius
                        };
                        styled(style, |offset| ramp(distance, offset))
                    },
                );
            }
        }
        assert_nothing(&dx, || {
            dx.draw_round_rect_aa((6.0, 5.0), (6.0, 30.0), (3.0, 3.0), 8, ink(), style)
        });
        assert_nothing(&dx, || {
            dx.draw_round_rect_aa((6.0, 5.0), (30.0, 5.0), (3.0, 3.0), 8, ink(), style)
        });
        // 半径が0より大きければ、1より小さくてもそのまま使う。
        let small = drawn(&dx, || {
            dx.draw_round_rect_aa(min, max, (0.125, 0.125), 8, ink(), style)
        });
        let one = drawn(&dx, || {
            dx.draw_round_rect_aa(min, max, (1.0, 1.0), 8, ink(), style)
        });
        // 角の画素の濃さが変わる。太さ3の線では、角が1画素外にある。
        let corner = if style == Line(3.0) { (5, 5) } else { (6, 5) };
        assert!(small.pixel(corner.0, corner.1)[0] > one.pixel(corner.0, corner.1)[0]);
        // 0以下の半径は1になる。点の数は、2より少なければ2になる。
        for radius in [(0.0, 0.0), (-3.0, -0.5)] {
            let draw = |radius, posnum| {
                drawn(&dx, || {
                    dx.draw_round_rect_aa(min, max, radius, posnum, ink(), style)
                })
            };
            let expected = draw((1.0, 1.0), 2);
            assert_pixels(&draw(radius, 0), |x, y| expected.pixel(x, y));
        }
        // 1画素より細ければ、幅の分だけ薄くなる。太さ3の線では、幅2.25の線を3画素に広げる。
        let (reach, opacity) = if style == Line(3.0) {
            (1.5, 0.75)
        } else {
            (0.5, 0.25)
        };
        assert_smooth(
            &dx,
            || dx.draw_round_rect_aa((7.375, 4.0), (7.625, 15.0), (1.0, 1e-6), 8, ink(), style),
            |x, y| {
                // 両端は、半径が`reach`の半円になる。
                let beyond = ((y - 9.5).abs() - 5.0).max(0.0);
                opacity * ramp((x - 7.5).hypot(beyond), reach)
            },
        );
        // 半径が大きければ、円になる。
        let expected = drawn(&dx, || {
            dx.draw_circle_aa((19.5, 17.5), 11.5, 124, 0.0, ink(), style)
        });
        let actual = drawn(&dx, || {
            dx.draw_round_rect_aa((8.0, 6.0), (32.0, 30.0), (99.0, 99.0), 32, ink(), style)
        });
        for y in 0..40 {
            for x in 0..48 {
                let (a, b) = (actual.pixel(x, y), expected.pixel(x, y));
                assert!((0..4).all(|i| a[i].abs_diff(b[i]) <= 2), "({x}, {y})");
            }
        }
    }
}

type Draw<'a> = Box<dyn Fn(ColorU8) -> Result<(), Error> + 'a>;

/// 縁を滑らかにしないすべての関数。どれも、(5, 5)の画素に描く。
fn solid_draws(dx: &Dx) -> Vec<(&'static str, Draw<'_>)> {
    let area = rect(5, 5, 6, 6);
    let around = [(4, 4), (8, 4), (4, 8)];
    let quadrangle = [(4, 4), (8, 4), (8, 8), (4, 8)];
    vec![
        (
            "draw_line",
            Box::new(|c| dx.draw_line((5, 5), (9, 5), c, 1)),
        ),
        ("太い線", Box::new(|c| dx.draw_line((5, 5), (9, 5), c, 3))),
        ("draw_box", Box::new(move |c| dx.draw_box(area, c, Fill))),
        ("枠", Box::new(move |c| dx.draw_box(area, c, Line(1)))),
        (
            "draw_circle",
            Box::new(|c| dx.draw_circle((5, 5), 1, c, Fill)),
        ),
        (
            "draw_oval",
            Box::new(|c| dx.draw_oval((5, 5), (2, 1), c, Fill)),
        ),
        (
            "draw_oval_rect",
            Box::new(move |c| dx.draw_oval_rect(area, c, true)),
        ),
        (
            "draw_triangle",
            Box::new(move |c| dx.draw_triangle(around, c, true)),
        ),
        (
            "三角形の枠",
            Box::new(|c| dx.draw_triangle([(5, 5), (9, 5), (5, 9)], c, false)),
        ),
        (
            "draw_quadrangle",
            Box::new(move |c| dx.draw_quadrangle(quadrangle, c, true)),
        ),
        (
            "draw_round_rect",
            Box::new(move |c| dx.draw_round_rect(rect(4, 4, 8, 8), (1, 1), c, true)),
        ),
        (
            "円の枠",
            Box::new(|c| dx.draw_circle((8, 5), 3, c, Line(1))),
        ),
        (
            "楕円の枠",
            Box::new(|c| dx.draw_oval((8, 5), (3, 2), c, Line(2))),
        ),
        (
            "角の丸い四角形の枠",
            Box::new(move |c| dx.draw_round_rect(rect(5, 3, 10, 9), (1, 1), c, false)),
        ),
        (
            "四角形の枠",
            Box::new(|c| dx.draw_quadrangle([(5, 5), (9, 5), (9, 9), (5, 9)], c, false)),
        ),
        ("draw_pixel", Box::new(|c| dx.draw_pixel((5, 5), c))),
        (
            "draw_pixel_set",
            Box::new(|color| {
                dx.draw_pixel_set(&[PointData {
                    position: (5, 5),
                    color,
                }])
            }),
        ),
        (
            "draw_line_set",
            Box::new(|color| {
                dx.draw_line_set(&[LineData {
                    start: (5, 5),
                    end: (5, 9),
                    color,
                }])
            }),
        ),
        (
            "draw_box_set",
            Box::new(move |color| dx.draw_box_set(&[RectData { rect: area, color }])),
        ),
    ]
}

/// 縁を滑らかにするすべての関数。どれも、(5, 5)の画素は縁にかからない。
fn smooth_draws(dx: &Dx) -> Vec<(&'static str, Draw<'_>)> {
    let (a, b) = ((1.5, 1.5), (9.5, 9.5));
    let triangle = [(0.0, 0.0), (15.0, 0.0), (0.0, 15.0)];
    let quadrangle = [(1.5, 1.5), (9.5, 1.5), (9.5, 9.5), (1.5, 9.5)];
    vec![
        (
            "draw_line_aa",
            Box::new(|c| dx.draw_line_aa((1.5, 5.0), (9.5, 5.0), c, 3.0)),
        ),
        (
            "draw_box_aa",
            Box::new(move |c| dx.draw_box_aa(a, b, c, Fill)),
        ),
        (
            "draw_circle_aa",
            Box::new(|c| dx.draw_circle_aa((5.0, 5.0), 3.0, 32, 0.0, c, Fill)),
        ),
        (
            "draw_oval_aa",
            Box::new(|c| dx.draw_oval_aa((5.0, 5.0), (3.0, 4.0), 32, c, Fill)),
        ),
        (
            "draw_triangle_aa",
            Box::new(move |c| dx.draw_triangle_aa(triangle, c, Fill)),
        ),
        (
            "draw_quadrangle_aa",
            Box::new(move |c| dx.draw_quadrangle_aa(quadrangle, c, Fill)),
        ),
        (
            "draw_round_rect_aa",
            Box::new(move |c| dx.draw_round_rect_aa(a, b, (1.0, 1.0), 4, c, Fill)),
        ),
    ]
}

#[test]
fn 色と不透明度と輝度をどの関数にも適用する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    let back = [100, 50, 200, 255];
    // 輝度を掛けると(100, 50, 30)、不透明度は153 * 85 / 255 = 51で、1/5になる。
    dx.set_draw_bright(255, 51, 153);
    dx.set_draw_blend_mode(BlendMode::Alpha, 85);
    let ink = color([100, 250, 50, 153]);
    // 青は200 + (30 - 200) / 5。
    let expected = [100, 50, 166, 214];
    // 色と輝度の積は、原典と同じく切り捨てる。
    let truncated = drawn(&dx, || {
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
        let result = dx.draw_pixel((0, 0), color([9, 9, 9, 255]));
        dx.set_draw_blend_mode(BlendMode::Alpha, 85);
        result
    });
    // 9 * 51 / 255 = 1.8、9 * 153 / 255 = 5.4。
    assert_eq!(truncated.pixel(0, 0), [9, 1, 5, 255]);
    for (name, draw) in solid_draws(&dx).into_iter().chain(smooth_draws(&dx)) {
        clear(&dx, back);
        draw(ink).unwrap();
        let actual = screen(&dx).pixel(5, 5);
        // アルファは255 + (51 - 255) / 5 = 214.2。
        assert_eq!(actual, expected, "{name}");
        assert_eq!(screen(&dx).pixel(15, 15), back, "{name}");
    }
    // 混ぜない設定では、縁を滑らかにしない関数はアルファも上書きし、滑らかにする関数は不透明度に使う。
    dx.set_draw_bright(255, 255, 255);
    dx.set_draw_blend_mode(BlendMode::NoBlend, 85);
    for (name, draw) in solid_draws(&dx) {
        clear(&dx, back);
        draw(ink).unwrap();
        assert_eq!(screen(&dx).pixel(5, 5), [100, 250, 50, 153], "{name}");
    }
    for (name, draw) in smooth_draws(&dx) {
        clear(&dx, back);
        draw(ink).unwrap();
        // 153 / 255 = 3/5。アルファは153 * 3/5 + 255 * 2/5 = 193.8。
        assert_eq!(screen(&dx).pixel(5, 5), [100, 170, 110, 194], "{name}");
    }
}

/// 描画先の色を残す方法。どれも、縁の画素は、描画先の色と、縁のかからない画素の色の間になる。
const KEEPING_MODES: [BlendMode; 21] = [
    BlendMode::NoBlend,
    BlendMode::Alpha,
    BlendMode::Add,
    BlendMode::Sub,
    BlendMode::Mul,
    BlendMode::DestColor,
    BlendMode::InvSrc,
    BlendMode::MulAlpha,
    BlendMode::AlphaX4,
    BlendMode::AddX4,
    BlendMode::HalfAdd,
    BlendMode::PmaAlpha,
    BlendMode::PmaAdd,
    BlendMode::PmaSub,
    BlendMode::PmaInvSrc,
    BlendMode::PmaAlphaX4,
    BlendMode::PmaAddX4,
    BlendMode::SpineNormal,
    BlendMode::SpineAdditive,
    BlendMode::SpineMultiply,
    BlendMode::SpineScreen,
];

const OTHER_MODES: [BlendMode; 7] = [
    BlendMode::InvDestColor,
    BlendMode::SrcColor,
    BlendMode::DstRgbSrcA,
    BlendMode::InvDestColorA,
    BlendMode::MulA,
    BlendMode::PmaInvDestColorA,
    BlendMode::PmaMulA,
];

/// 足しても引いても0から255の範囲に収まり、4倍もできる色。
const BLEND_BACK: Rgba = [120, 130, 90, 60];
const BLEND_INK: Rgba = [30, 20, 10, 255];

#[test]
fn どの方法でも単色の画像と同じように混ぜる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    // 混ぜる計算が正しいことは、画像で`tests/blend.rs`が確かめている。
    let graph = alpha_graph(&dx, 2, &[BLEND_INK; 4]);
    for mode in KEEPING_MODES.into_iter().chain(OTHER_MODES) {
        for param in [255, 128, 0] {
            dx.set_draw_blend_mode(mode, param);
            clear(&dx, BLEND_BACK);
            dx.draw_graph(4, 4, &graph, false).unwrap();
            let expected = screen(&dx).pixel(5, 5);
            for (name, draw) in solid_draws(&dx) {
                clear(&dx, BLEND_BACK);
                draw(color(BLEND_INK)).unwrap();
                let actual = screen(&dx).pixel(5, 5);
                assert_eq!(actual, expected, "{mode:?}({param})、{name}");
            }
            if mode == BlendMode::NoBlend || mode == BlendMode::Mul {
                // アルファの計算が違う。色は、縁の滑らかな図形でも変わらない。
                for (name, draw) in smooth_draws(&dx) {
                    clear(&dx, BLEND_BACK);
                    draw(color(BLEND_INK)).unwrap();
                    let actual = screen(&dx).pixel(5, 5);
                    assert_eq!(actual[..3], expected[..3], "{mode:?}({param})、{name}");
                }
                continue;
            }
            for (name, draw) in smooth_draws(&dx) {
                clear(&dx, BLEND_BACK);
                draw(color(BLEND_INK)).unwrap();
                let actual = screen(&dx).pixel(5, 5);
                assert_eq!(actual, expected, "{mode:?}({param})、{name}");
            }
        }
    }
}

#[test]
fn どの方法でも縁を滑らかにする() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    let premul_alpha = CustomBlend {
        rgb: BlendDesc {
            src: Blend::One,
            dest: Blend::InvSrcAlpha,
            op: BlendOp::Add,
        },
        alpha: BlendDesc {
            src: Blend::One,
            dest: Blend::InvSrcAlpha,
            op: BlendOp::Add,
        },
    };
    let straight_alpha = CustomBlend {
        rgb: BlendDesc {
            src: Blend::SrcAlpha,
            ..premul_alpha.rgb
        },
        ..premul_alpha
    };
    for add_color in [(0, 0, 0), (12, -4, 8)] {
        dx.set_draw_add_color(add_color.0, add_color.1, add_color.2);
        for mode in KEEPING_MODES
            .into_iter()
            .chain([premul_alpha, straight_alpha].map(BlendMode::Custom))
        {
            for param in [255, 128] {
                dx.set_draw_blend_mode(mode, param);
                clear(&dx, BLEND_BACK);
                // 左右の縁が、画素の中央を通る。
                dx.draw_box_aa((3.5, 3.0), (9.5, 9.0), color(BLEND_INK), Fill)
                    .unwrap();
                let image = screen(&dx);
                let full = image.pixel(6, 6);
                // 縁のかからない画素は、縁を滑らかにしない図形と同じになる。`MulAlpha`だけは、足す色にも
                // `param`が掛かる。
                if mode != BlendMode::MulAlpha || param == 255 {
                    clear(&dx, BLEND_BACK);
                    dx.draw_box(rect(3, 3, 9, 9), color(BLEND_INK), Fill)
                        .unwrap();
                    let solid = screen(&dx).pixel(6, 6);
                    assert_eq!(full[..3], solid[..3], "{mode:?}({param})、{add_color:?}");
                }
                let context = format!("{mode:?}({param})、{add_color:?}");
                // 画像の色を無視する設定は、図形の縁に影響しない。
                dx.set_ignore_draw_graph_color(true);
                clear(&dx, BLEND_BACK);
                dx.draw_box_aa((3.5, 3.0), (9.5, 9.0), color(BLEND_INK), Fill)
                    .unwrap();
                let ignored = screen(&dx);
                dx.set_ignore_draw_graph_color(false);
                assert_eq!(ignored.pixel(3, 6), image.pixel(3, 6), "{context}");
                for (x, y) in [(2, 6), (10, 6), (6, 2), (6, 9)] {
                    assert_eq!(image.pixel(x, y), BLEND_BACK, "{context}、({x}, {y})");
                }
                for x in [3, 9] {
                    let actual = image.pixel(x, 6);
                    for i in 0..3 {
                        let expected = f64::midpoint(full[i].into(), BLEND_BACK[i].into());
                        // 縁のかからない画素の誤差の半分と、縁の画素の誤差。混ぜる前の2つの値の変換と、
                        // 結果の変換で、どちらも最大で0.6の3倍になる。
                        let error = (f64::from(actual[i]) - expected).abs();
                        assert!(error < 1.5 * 1.8, "{context}: {actual:?}と{full:?}の{i}");
                    }
                }
            }
        }
    }
}

#[test]
fn 明るい色でも縁は中間の濃さになる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    // 倍率か足す色で、色が255を超える。黒い背景では、縁の画素が、縁のかからない画素の半分になる。
    let black = [0, 0, 0, 255];
    let ink = color([200, 90, 30, 255]);
    for mode in [
        BlendMode::Alpha,
        BlendMode::Add,
        BlendMode::AlphaX4,
        BlendMode::AddX4,
        BlendMode::HalfAdd,
        BlendMode::PmaAlpha,
        BlendMode::PmaAdd,
        BlendMode::PmaAlphaX4,
        BlendMode::PmaAddX4,
    ] {
        for add_color in [(0, 0, 0), (100, 200, -20), (i32::MAX, i32::MIN, 300)] {
            dx.set_draw_add_color(add_color.0, add_color.1, add_color.2);
            for param in [255, 128] {
                dx.set_draw_blend_mode(mode, param);
                clear(&dx, black);
                dx.draw_box_aa((3.5, 3.0), (9.5, 9.0), ink, Fill).unwrap();
                let image = screen(&dx);
                let (edge, full) = (image.pixel(3, 6), image.pixel(6, 6));
                for i in 0..3 {
                    let error = (f64::from(edge[i]) - f64::from(full[i]) / 2.0).abs();
                    // 許容誤差の根拠は「どの方法でも縁を滑らかにする」と同じ。
                    assert!(
                        error < 1.5 * 1.8,
                        "{mode:?}({param})、{add_color:?}: {edge:?}と{full:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn 細い矩形はどの方法でも縁と同じように薄くなる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    let premul_alpha = BlendMode::Custom(CustomBlend {
        rgb: BlendDesc {
            src: Blend::One,
            dest: Blend::InvSrcAlpha,
            op: BlendOp::Add,
        },
        alpha: BlendDesc {
            src: Blend::One,
            dest: Blend::InvSrcAlpha,
            op: BlendOp::Add,
        },
    });
    for add_color in [
        (0, 0, 0),
        (12, -4, 8),
        (100, 200, -20),
        (i32::MAX, i32::MIN, 300),
    ] {
        dx.set_draw_add_color(add_color.0, add_color.1, add_color.2);
        for mode in KEEPING_MODES.into_iter().chain([premul_alpha]) {
            for (ink, param) in [
                (BLEND_INK, 255),
                ([200, 90, 30, 255], 255),
                ([200, 90, 30, 255], 128),
            ] {
                dx.set_draw_blend_mode(mode, param);
                clear(&dx, BLEND_BACK);
                // 幅が0.25の矩形と、縁が画素の4分の1にかかる矩形。
                dx.draw_box_aa((6.375, 3.0), (6.625, 9.0), color(ink), Fill)
                    .unwrap();
                dx.draw_box_aa((9.75, 3.0), (13.0, 9.0), color(ink), Fill)
                    .unwrap();
                let image = screen(&dx);
                let (thin, edge) = (image.pixel(6, 6), image.pixel(9, 6));
                for i in 0..3 {
                    // どちらも、混ぜる前の2つの値と結果の変換で、最大で0.6の3倍ずれる。
                    let error = (f64::from(thin[i]) - f64::from(edge[i])).abs();
                    assert!(
                        error < 2.0 * 1.8,
                        "{mode:?}({param})、{ink:?}、{add_color:?}: {thin:?}と{edge:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn 自作の混ぜる方法でも縁を滑らかにする() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    let draw = |src, op, back| {
        let desc = BlendDesc {
            src,
            dest: Blend::One,
            op,
        };
        let blend = CustomBlend {
            rgb: desc,
            alpha: desc,
        };
        dx.set_draw_blend_mode(BlendMode::Custom(blend), 255);
        clear(&dx, back);
        let ink = color([200, 90, 30, 255]);
        dx.draw_box_aa((3.5, 3.0), (9.5, 9.0), ink, Fill).unwrap();
        dx.draw_box_aa((12.375, 3.0), (12.625, 9.0), ink, Fill)
            .unwrap();
        screen(&dx)
    };
    // 黒に足すか、黒との大きい方を選ぶので、割合を掛けた色になる。`SrcAlphaSat`は、背景のアルファが0なら
    // `SrcAlpha`と同じになる。`Max`では、係数を使わない。
    for (src, op) in [
        (Blend::SrcAlpha, BlendOp::Add),
        (Blend::SrcAlphaSat, BlendOp::Add),
        (Blend::One, BlendOp::Add),
        (Blend::SrcAlpha, BlendOp::Max),
        (Blend::SrcAlphaSat, BlendOp::Max),
        (Blend::One, BlendOp::Max),
    ] {
        let image = draw(src, op, [0; 4]);
        for (x, opacity) in [(2, 0.0), (3, 0.5), (6, 1.0), (9, 0.5), (12, 0.25)] {
            let actual = image.pixel(x, 6);
            for (actual, ink) in actual.into_iter().zip([200.0, 90.0, 30.0]) {
                // 許容誤差の根拠は「どの方法でも縁を滑らかにする」と同じ。
                let error = (f64::from(actual) - ink * opacity).abs();
                assert!(error < 1.8, "{src:?}、{op:?}、{x}: {actual}");
            }
        }
    }
    // `Min`では、縁を滑らかにできない。図形より濃い縁もできない。
    for src in [Blend::SrcAlpha, Blend::One] {
        let image = draw(src, BlendOp::Min, [255; 4]);
        for (x, expected) in [(2, [255; 3]), (3, [200, 90, 30]), (6, [200, 90, 30])] {
            assert_eq!(image.pixel(x, 6)[..3], expected, "{src:?}、{x}");
        }
    }
}

#[test]
fn 縁を滑らかにしても色の計算は同じように0から255に収まる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    for ink in [BLEND_INK, [200, 90, 30, 255]] {
        for add_color in [(300, -200, 240), (i32::MAX, i32::MIN, 230)] {
            dx.set_draw_add_color(add_color.0, add_color.1, add_color.2);
            for mode in KEEPING_MODES {
                dx.set_draw_blend_mode(mode, 255);
                clear(&dx, BLEND_BACK);
                dx.draw_box(rect(3, 3, 9, 9), color(ink), Fill).unwrap();
                let solid = screen(&dx).pixel(6, 6);
                clear(&dx, BLEND_BACK);
                dx.draw_box_aa((3.5, 3.0), (9.5, 9.0), color(ink), Fill)
                    .unwrap();
                let smooth = screen(&dx).pixel(6, 6);
                assert_eq!(smooth[..3], solid[..3], "{mode:?}、{ink:?}、{add_color:?}");
            }
        }
    }
}

#[test]
fn 描画の設定に従う() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    for (name, draw) in solid_draws(&dx).into_iter().chain(smooth_draws(&dx)) {
        let check = |expected: Rgba, context: &str| {
            clear(&dx, BACK);
            draw(ink()).unwrap();
            assert_eq!(screen(&dx).pixel(5, 5), expected, "{name}: {context}");
        };
        check(INK, "既定の設定");
        // 画像の色だけを無視する設定なので、図形の色は変わらない。
        dx.set_ignore_draw_graph_color(true);
        check(INK, "画像の色を無視");
        dx.set_ignore_draw_graph_color(false);
        dx.set_draw_add_color(20, -30, 0);
        check([220, 120, 100, 255], "足す色");
        dx.set_draw_add_color(0, 0, 0);
        dx.set_draw_area(rect(6, 0, 16, 16));
        check(BACK, "範囲の外");
        dx.set_draw_area(rect(5, 5, 6, 6));
        check(INK, "範囲の中");
        dx.set_draw_area_full();
        dx.set_draw_alpha_test(Some((CmpType::Less, 255)));
        check(BACK, "アルファテスト");
        dx.set_draw_alpha_test(None);
        dx.set_write_alpha_channel_flag(false);
        check([200, 150, 100, 6], "アルファを書き込まない");
        dx.set_write_alpha_channel_flag(true);
    }
    // Z値を比べて、手前にあるものだけを描く。
    dx.set_use_z_buffer_flag(true);
    for (name, draw) in solid_draws(&dx).into_iter().chain(smooth_draws(&dx)) {
        for (z, expected) in [(0.25, INK), (0.75, BACK)] {
            clear(&dx, BACK);
            dx.set_write_z_buffer_flag(true);
            dx.clear_draw_screen_z_buffer().unwrap();
            dx.set_draw_z(0.5).unwrap();
            dx.draw_box(rect(0, 0, 16, 16), color(BACK), Fill).unwrap();
            dx.set_draw_z(z).unwrap();
            draw(ink()).unwrap();
            assert_eq!(screen(&dx).pixel(5, 5), expected, "{name}: Z値が{z}");
        }
    }
    dx.set_use_z_buffer_flag(false);
    // 縁を滑らかにする描画が、ほかの描画の設定を変えない。
    let before = (dx.draw_mode(), dx.draw_blend_mode());
    dx.draw_circle_aa((5.0, 5.0), 3.0, 16, 0.0, ink(), Fill)
        .unwrap();
    assert_eq!((dx.draw_mode(), dx.draw_blend_mode()), before);
}

fn scaling(scale: f64) -> MatrixD {
    MatrixD::scaling(VectorD::new(scale, scale, 1.0))
}

#[test]
fn 変換行列で拡大する() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(48, 40).init().unwrap();
    let double = scaling(2.0);
    let circle = drawn(&dx, || dx.draw_circle((11, 9), 8, ink(), Fill));
    let ring = drawn(&dx, || dx.draw_circle((11, 9), 8, ink(), Line(1)));
    dx.set_transform_to_2d(double).unwrap();
    // 1画素が2x2画素になる。隙間はできない。
    for (style, original) in [(Fill, circle), (Line(1), ring)] {
        let image = drawn(&dx, || dx.draw_circle((11, 9), 8, ink(), style));
        assert_pixels(&image, |x, y| original.pixel(x / 2, y / 2));
    }
    assert_drawn(
        &dx,
        || dx.draw_box(rect(3, 4, 9, 8), ink(), Fill),
        |x, y| (6..18).contains(&x) && (8..16).contains(&y),
    );
    // 点と、太さが1の線は、太くならない。
    assert_drawn(
        &dx,
        || dx.draw_pixel((5, 7), ink()),
        // 点の中心は、画素の境目の(11, 15)になる。境目では、左上の画素を描く。
        |x, y| (x, y) == (10, 14),
    );
    let image = drawn(&dx, || dx.draw_line((2, 5), (12, 5), ink(), 1));
    let rows: BTreeSet<_> = (0..40)
        .filter(|&y| (0..48).any(|x| image.pixel(x, y) == INK))
        .collect();
    assert_eq!(rows.len(), 1);
    // 縁を滑らかにする図形では、縁の幅も2画素になる。
    assert_smooth(
        &dx,
        || dx.draw_box_aa((3.0, 4.0), (9.0, 8.0), ink(), Fill),
        |x, y| {
            let (x, y) = (x / 2.0, y / 2.0);
            ramp(3.0 - x, 0.0) * ramp(x - 9.0, 0.0) * ramp(4.0 - y, 0.0) * ramp(y - 8.0, 0.0)
        },
    );
    // 角の丸い四角形は、縁を滑らかにしない。
    let image = drawn(&dx, || {
        dx.draw_round_rect(rect(3, 4, 13, 14), (4, 4), ink(), true)
    });
    for y in 0..40 {
        for x in 0..48 {
            assert!([INK, BACK].contains(&image.pixel(x, y)));
        }
    }
    // 画面よりはるかに大きい図形でも、平行移動だけなら、座標をずらして描くのと同じになる。
    for r in [5000, 20000, 1_000_000] {
        // 縁が画面を斜めに横切る。
        let offset = (f64::from(r) * std::f64::consts::FRAC_1_SQRT_2) as i32;
        let area = rect(4, 20 - r, 40, 25);
        for style in [Fill, Line(1), Line(4)] {
            let fill = style == Fill;
            dx.set_transform_to_2d(MatrixD::IDENTITY).unwrap();
            let circle = drawn(&dx, || {
                dx.draw_circle((24 + offset, 20 + offset), r, ink(), style)
            });
            let round = drawn(&dx, || dx.draw_round_rect(area, (16, 30), ink(), fill));
            dx.set_transform_to_2d(MatrixD::translation(VectorD::new(3.0, -2.0, 0.0)))
                .unwrap();
            let moved = drawn(&dx, || {
                dx.draw_circle((21 + offset, 22 + offset), r, ink(), style)
            });
            assert_pixels(&moved, |x, y| circle.pixel(x, y));
            let moved = drawn(&dx, || {
                let area = rect(area.left - 3, area.top + 2, area.right - 3, area.bottom + 2);
                dx.draw_round_rect(area, (16, 30), ink(), fill)
            });
            assert_pixels(&moved, |x, y| round.pixel(x, y));
        }
    }
    // 45度回しても、画面を覆う円は欠けない。
    let eighth = std::f64::consts::FRAC_PI_4;
    for angle in [eighth, -eighth, 3.0 * eighth, -3.0 * eighth] {
        dx.set_transform_to_2d(MatrixD::rotation_z(angle)).unwrap();
        let image = drawn(&dx, || dx.draw_circle((0, 0), 500, ink(), Fill));
        assert_pixels(&image, |_, _| INK);
    }
    // 縮小すると画面に入る図形も描く。
    dx.set_transform_to_2d(scaling(0.25)).unwrap();
    let image = drawn(&dx, || dx.draw_circle((96, 80), 60, ink(), Fill));
    assert_eq!(image.pixel(24, 34), INK);
    assert_eq!(image.pixel(24, 6), INK);
    assert_eq!(image.pixel(24, 36), BACK);
}

#[test]
fn 線が短い半径より太い楕円は全体を塗る() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(48, 40).init().unwrap();
    // 太さ5の線は、半径の外側に2画素、内側に2画素広がる。内側の半径が0以下になる。
    for (rx, ry) in [(2, 9), (1, 9), (9, 2), (9, 1)] {
        let filled = drawn(&dx, || {
            dx.draw_oval((23, 19), (rx + 2, ry + 2), ink(), Fill)
        });
        let framed = drawn(&dx, || dx.draw_oval((23, 19), (rx, ry), ink(), Line(5)));
        assert_pixels(&framed, |x, y| filled.pixel(x, y));
    }
}

#[test]
fn 点の数の上限を超えると上限と同じになる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(320, 320).init().unwrap();
    let circle = |posnum| {
        drawn(&dx, || {
            dx.draw_circle_aa((10.0, 10.0), 300.0, posnum, 0.0, ink(), Fill)
        })
    };
    let round = |posnum| {
        drawn(&dx, || {
            let (min, max) = ((-290.0, -290.0), (310.0, 310.0));
            dx.draw_round_rect_aa(min, max, (300.0, 300.0), posnum, ink(), Fill)
        })
    };
    let differs = |a: &Image, b: &Image| {
        (0..320 * 320).any(|i| a.pixel(i % 320, i / 320) != b.pixel(i % 320, i / 320))
    };
    for (draw, limit) in [(&circle as &dyn Fn(u32) -> Image, 256), (&round, 64)] {
        let image = draw(limit);
        assert!(!differs(&draw(limit + 1), &image), "{limit}");
        assert!(differs(&draw(limit - 1), &image), "{limit}");
    }
}

#[test]
fn 半径が線の太さに近い円の中心は隙間の分だけ薄くなる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    // 太さ2の線の内側の半径は、円の半径より1小さい。
    for (radius, hole) in [(1.0, 0.0), (1.25, 0.5), (1.45, 0.9), (1.5, 1.0)] {
        let image = drawn(&dx, || {
            dx.draw_circle_aa((7.0, 7.0), radius, 64, 0.0, ink(), Line(2.0))
        });
        let actual = f64::from(image.pixel(7, 7)[0]);
        let expected = f64::from(BACK[0]) + f64::from(INK[0] - BACK[0]) * (1.0 - hole);
        // 許容誤差の根拠は`assert_smooth`と同じ。
        assert!(
            (actual - expected).abs() < 200.0 * 0.01 + 0.6,
            "半径{radius}: {actual}は{expected}と違う"
        );
    }
}

#[test]
fn 種類の違う図形を呼んだ順に重ねる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    let graph = alpha_graph(&dx, 1, &[[1, 1, 1, 255]]);
    let colors: [Rgba; 6] = std::array::from_fn(|i| [40 * i as u8 + 10, 7, 9, 255]);
    let draws: [Draw<'_>; 6] = [
        Box::new(|c| dx.draw_box(rect(0, 0, 6, 1), c, Fill)),
        Box::new(|c| dx.draw_line((1, 0), (6, 0), c, 1)),
        Box::new(|c| dx.draw_pixel((2, 0), c)),
        Box::new(|c| dx.draw_box_aa((3.0, 0.0), (6.0, 1.0), c, Fill)),
        Box::new(|_| dx.draw_graph(4, 0, &graph, true)),
        Box::new(|c| dx.draw_line((5, 0), (6, 0), c, 1)),
    ];
    clear(&dx, BACK);
    for (draw, ink) in draws.iter().zip(colors) {
        draw(color(ink)).unwrap();
    }
    let image = screen(&dx);
    let row: [Rgba; 6] = std::array::from_fn(|x| image.pixel(x as u32, 0));
    // 画素ごとに、最後に描いたものが残る。5番目は画像の色になる。
    let mut expected = colors;
    expected[4] = [1, 1, 1, 255];
    assert_eq!(row, expected);
}

#[test]
fn 同じ種類の図形は1回にまとめて描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    let count = |draw: &dyn Fn() -> Result<(), Error>| {
        dx.screen_flip().unwrap();
        draw().unwrap();
        dx.screen_flip().unwrap();
        dx.draw_call_count()
    };
    assert_eq!(
        count(&|| {
            dx.draw_box(rect(0, 0, 3, 3), ink(), Fill)?;
            dx.draw_circle((8, 8), 3, color([1, 2, 3, 4]), Line(1))?;
            dx.draw_triangle([(0, 0), (9, 3), (4, 9)], ink(), true)
        }),
        1
    );
    assert_eq!(
        count(&|| {
            dx.draw_line((0, 0), (5, 5), ink(), 1)?;
            dx.draw_triangle([(0, 0), (9, 3), (4, 9)], ink(), false)?;
            dx.draw_pixel((1, 1), ink())?;
            dx.draw_pixel((2, 1), ink())
        }),
        2
    );
}

#[test]
fn 画像を描画先にすると画像の大きさまで描く() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    let graph = dx.make_screen(24, 8, true).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    // 画面より右にはみ出し、画像の下にはみ出す。
    type Inside = fn(u32, u32) -> bool;
    let draws: [(Draw<'_>, Inside); 3] = [
        (
            Box::new(|c| dx.draw_box(rect(12, 5, 40, 20), c, Fill)),
            |x, y| x >= 12 && y >= 5,
        ),
        (
            Box::new(|c| dx.draw_oval_rect(rect(-90, 3, 100, 4), c, true)),
            |_, y| y == 3,
        ),
        (Box::new(|c| dx.draw_pixel((23, 7), c)), |x, y| {
            (x, y) == (23, 7)
        }),
    ];
    for (draw, inside) in draws {
        clear(&dx, BACK);
        draw(ink()).unwrap();
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        let image = read_back_graph(&dx, &graph, 0).unwrap();
        assert_eq!((image.width, image.height), (24, 8));
        assert_pixels(&image, |x, y| if inside(x, y) { INK } else { BACK });
        dx.set_draw_screen(&graph).unwrap();
    }
}

#[test]
fn 有限でない値はエラーになる() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    let c = ink();
    let p = (3.0, 3.0);
    let q = (9.0, 9.0);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let (bad_x, bad_y) = ((bad, 3.0), (3.0, bad));
        let mut cases = vec![
            ("thickness", dx.draw_line_aa(p, q, c, bad)),
            ("style", dx.draw_box_aa(p, q, c, Line(bad))),
            ("radius", dx.draw_circle_aa(p, bad, 9, 0.0, c, Fill)),
            ("angle", dx.draw_circle_aa(p, 3.0, 9, bad.into(), c, Fill)),
            ("style", dx.draw_circle_aa(p, 3.0, 9, 0.0, c, Line(bad))),
            ("style", dx.draw_oval_aa(p, q, 9, c, Line(bad))),
            (
                "style",
                dx.draw_triangle_aa([p, q, (3.0, 9.0)], c, Line(bad)),
            ),
            (
                "style",
                dx.draw_quadrangle_aa([p, (9.0, 3.0), q, (3.0, 9.0)], c, Line(bad)),
            ),
            ("style", dx.draw_round_rect_aa(p, q, p, 4, c, Line(bad))),
        ];
        for bad in [bad_x, bad_y] {
            cases.extend([
                ("start, end", dx.draw_line_aa(bad, q, c, 1.0)),
                ("start, end", dx.draw_line_aa(p, bad, c, 1.0)),
                ("corner1, corner2", dx.draw_box_aa(bad, q, c, Fill)),
                ("corner1, corner2", dx.draw_box_aa(p, bad, c, Fill)),
                ("center", dx.draw_circle_aa(bad, 3.0, 9, 0.0, c, Fill)),
                ("center", dx.draw_oval_aa(bad, q, 9, c, Fill)),
                ("radius", dx.draw_oval_aa(p, bad, 9, c, Fill)),
                (
                    "corner1, corner2",
                    dx.draw_round_rect_aa(bad, q, p, 4, c, Fill),
                ),
                (
                    "corner1, corner2",
                    dx.draw_round_rect_aa(p, bad, p, 4, c, Fill),
                ),
                ("radius", dx.draw_round_rect_aa(p, q, bad, 4, c, Fill)),
            ]);
            for i in 0..4 {
                let mut points = [p, (9.0, 3.0), q, (3.0, 9.0)];
                points[i] = bad;
                cases.push(("points", dx.draw_quadrangle_aa(points, c, Fill)));
                if let Ok(points) = <[_; 3]>::try_from(&points[..3])
                    && i < 3
                {
                    cases.push(("points", dx.draw_triangle_aa(points, c, Fill)));
                }
            }
        }
        for (i, (expected, result)) in cases.into_iter().enumerate() {
            match result {
                Err(Error::Core(CoreError::InvalidArgument { name, .. })) => {
                    assert_eq!(name, expected, "{i}番目");
                }
                other => panic!("{i}番目: {other:?}"),
            }
        }
    }
}

#[test]
fn 描画を使わない設定ではエラーになる() {
    let _lock = common::lock();
    let dx = common::builder().not_draw(true).init().unwrap();
    for (name, draw) in solid_draws(&dx).into_iter().chain(smooth_draws(&dx)) {
        assert_eq!(
            draw(ink()),
            Err(Error::Graphics(GraphicsError::Disabled)),
            "{name}"
        );
    }
}

#[test]
fn 極端な値でも止まらない() {
    let _lock = common::lock();
    let dx = common::builder().graph_mode(16, 16).init().unwrap();
    const VALUES: [i32; 5] = [i32::MIN, -1, 0, 1, i32::MAX];
    let c = ink();
    for matrix in [MatrixD::IDENTITY, scaling(1e-6), scaling(1e30)] {
        dx.set_transform_to_2d(matrix).unwrap();
        for a in VALUES {
            for b in VALUES {
                let area = rect(a, b, b, a);
                for fill in [true, false] {
                    dx.draw_oval_rect(rect(-1, b, a, 5), c, fill).unwrap();
                    dx.draw_round_rect(area, (a, b), c, fill).unwrap();
                    dx.draw_triangle([(a, b), (b, a), (0, a)], c, fill).unwrap();
                    dx.draw_quadrangle([(a, b), (b, b), (b, a), (a, 0)], c, fill)
                        .unwrap();
                }
                for style in [Fill, Line(0), Line(1), Line(2), Line(u32::MAX)] {
                    dx.draw_box(area, c, style).unwrap();
                    dx.draw_circle((a, 1), b, c, style).unwrap();
                    dx.draw_oval((1, a), (b, i32::MAX), c, style).unwrap();
                    dx.draw_oval((1, a), (i32::MAX, b), c, style).unwrap();
                }
                for thickness in [0, 1, 2, u32::MAX] {
                    dx.draw_line((a, b), (b, a), c, thickness).unwrap();
                    dx.draw_line((a, b), (a, a), c, thickness).unwrap();
                }
                dx.draw_pixel((a, b), c).unwrap();
            }
        }
        const REALS: [f32; 6] = [-f32::MAX, -1.0, 0.0, 1e-30, 1.0, f32::MAX];
        for a in REALS {
            for b in REALS {
                for style in [Fill, Line(-f32::MAX), Line(1.0), Line(f32::MAX)] {
                    dx.draw_box_aa((a, b), (b, 3.0), c, style).unwrap();
                    dx.draw_circle_aa((a, 1.0), b, 5, 1e300, c, style).unwrap();
                    dx.draw_oval_aa((1.0, 1.0), (a, b), u32::MAX, c, style)
                        .unwrap();
                    dx.draw_round_rect_aa((a, b), (b, 3.0), (a, b), u32::MAX, c, style)
                        .unwrap();
                    dx.draw_oval_aa((1.0, 1.0), (a, b), 5, c, style).unwrap();
                    dx.draw_triangle_aa([(a, b), (b, a), (0.0, a)], c, style)
                        .unwrap();
                    dx.draw_quadrangle_aa([(a, b), (b, b), (b, a), (a, 0.0)], c, style)
                        .unwrap();
                    dx.draw_round_rect_aa((a, b), (b, 3.0), (a, b), 3, c, style)
                        .unwrap();
                }
                dx.draw_line_aa((a, b), (b, 1.0), c, a).unwrap();
            }
        }
        dx.render_vertex().unwrap();
    }
    // その後も、ふつうに描ける。
    dx.set_transform_to_2d(MatrixD::IDENTITY).unwrap();
    assert_drawn(&dx, || dx.draw_pixel((4, 4), c), |x, y| (x, y) == (4, 4));
}
