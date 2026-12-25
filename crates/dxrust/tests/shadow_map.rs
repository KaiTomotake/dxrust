//! シャドウマップの試験。
//!
//! 期待値は、原典の`NS_SetShadowMapLightDirection`、`NS_ShadowMap_DrawSetup`、`Graphics_ShadowMap_RefreshMatrix`と、
//! シェーダー`Base_3D_PixelLighting_PS.hlsl`の式を`f64`で計算して求める。

#![cfg(windows)]

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};

use common::{
    assert_pixels,
    device::recover,
    graph::{Rgba, alpha_graph, clear, color, opaque_graph, screen},
    scene::{FACING, HEIGHT, WIDTH, builder, ortho, set_ortho_camera, set_perspective_camera, v},
    shader,
};
use dxrust::{
    BaseImage,
    BillboardStyle,
    BlendMode,
    CmpType,
    ColorData,
    ColorF,
    CoreError,
    DrawMode,
    DrawScreen,
    Dx,
    Error,
    FogMode,
    Graph,
    GraphicsError,
    HandleType,
    ImageError,
    Light,
    LightRangeAtten,
    MaterialParam,
    MatrixD,
    Rect,
    RotaGraphStyle,
    ShadowMap,
    ShapeStyle,
    Vector,
    VectorD,
    Vertex2d,
    Vertex3d,
    WriteZMode,
    testing::{Image, holds_shadow_map, read_back_graph, read_back_shadow_map, read_back_z_buffer},
};

const BACK: Rgba = [9, 8, 7, 255];
const WHITE: Rgba = [255; 4];
const ZERO: VectorD = VectorD::new(0.0, 0.0, 0.0);

/// シャドウマップの1辺の画素の数。
const SIZE: u32 = 256;

/// 8ビットの色の、期待値との差の上限。8ビットへの変換の誤差は、Direct3D 11の仕様で0.6以下になる。残りは`f32`の計算の誤差。
const COLOR_TOLERANCE: f64 = 0.65;

/// 深度の、期待値との差の上限。1未満の16ビットの小数の間隔は最大で2^-11で、変換の誤差は、切り捨てでもこの1つ分になる。
/// 残りは`f32`の計算の誤差。
const DEPTH_TOLERANCE: f64 = 1.0 / 2048.0 + 2e-6;

/// 記録する範囲。`set_ortho_camera`のカメラに映るものがすべて入る。
const AREA: (VectorD, VectorD) = (
    VectorD::new(-60.0, -50.0, 0.0),
    VectorD::new(60.0, 50.0, 100.0),
);

/// どの軸とも平行でない光の向き。
const DIRECTION: VectorD = VectorD::new(0.3, -0.4, 0.8);

fn unit(vector: VectorD) -> VectorD {
    vector.normalize().unwrap()
}

fn corners((min, max): (VectorD, VectorD)) -> [VectorD; 8] {
    std::array::from_fn(|i| {
        v(
            if i % 2 == 0 { min.x } else { max.x },
            if i / 2 % 2 == 0 { min.y } else { max.y },
            if i / 4 == 0 { min.z } else { max.z },
        )
    })
}

/// 光源から見た座標の計算。
#[derive(Debug, Clone, Copy)]
struct LightView {
    /// 右、上、奥の向き。
    axes: [VectorD; 3],
    min: [f64; 3],
    size: [f64; 3],
}

impl LightView {
    fn new(direction: VectorD, corners: &[VectorD]) -> Self {
        let z = unit(direction);
        let mut x = v(0.0, 1.0, 0.0).cross(z);
        if x.square_size() <= 0.0000001 {
            x = v(1.0, 0.0, 0.0).cross(z);
        }
        let axes = [unit(x), unit(z.cross(x)), z];
        let min = axes.map(|axis| {
            let values = corners.iter().map(|corner| corner.dot(axis));
            values.fold(f64::MAX, f64::min)
        });
        let max = axes.map(|axis| {
            let values = corners.iter().map(|corner| corner.dot(axis));
            values.fold(f64::MIN, f64::max)
        });
        Self {
            axes,
            min,
            size: [0, 1, 2].map(|i| max[i] - min[i]),
        }
    }

    fn standard() -> Self {
        Self::new(DIRECTION, &corners(AREA))
    }

    /// 射影後の座標。Xは左端が-1で右端が1、Yは下端が-1で上端が1、Zは手前が0で奥が1。
    fn project(&self, position: VectorD) -> [f64; 3] {
        let [x, y, z] =
            [0, 1, 2].map(|i| (position.dot(self.axes[i]) - self.min[i]) / self.size[i]);
        [x * 2.0 - 1.0, y * 2.0 - 1.0, z]
    }

    /// 射影後の座標が`(x, y, z)`になる、ワールド座標。
    fn unproject(&self, [x, y, z]: [f64; 3]) -> VectorD {
        let rates = [(x + 1.0) / 2.0, (y + 1.0) / 2.0, z];
        let distances = [0, 1, 2].map(|i| self.min[i] + self.size[i] * rates[i]);
        (0..3).fold(ZERO, |sum, i| sum + self.axes[i] * distances[i])
    }

    /// 1辺が`size`画素のシャドウマップの、画素の中心の射影後の座標。
    fn pixel_center(size: u32, x: u32, y: u32) -> (f64, f64) {
        let rate = |value: u32| (f64::from(value) + 0.5) / f64::from(size) * 2.0 - 1.0;
        (rate(x), -rate(y))
    }

    /// 中心が`(x, y)`、半分の大きさが`half`で、深度が`z`の、光に垂直な四角形。座標は射影後の座標。
    fn facing_quad(&self, (x, y): (f64, f64), half: f64, z: f64) -> [VectorD; 4] {
        [(-1.0, 1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
            .map(|(dx, dy)| self.unproject([x + dx * half, y + dy * half, z]))
    }
}

/// 影にならずに残る光の割合。`depth`はシャドウマップの深度、`z`は面の深度。
fn rate(depth: f64, z: f64, adjust: f64, gradation: f64) -> f64 {
    let t = ((depth + adjust - z + gradation) / gradation).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn vertex(position: VectorD, normal: VectorD, diffuse: Rgba) -> Vertex3d<f64> {
    Vertex3d {
        position,
        normal,
        uv: (0.0, 0.0),
        diffuse: color(diffuse),
        specular: color([90, 130, 170, 255]),
    }
}

/// 左上、右上、左下、右下の順の、四角形の番号。
const QUAD: [u16; 6] = [0, 1, 2, 3, 2, 1];

/// 四隅が`corners`の、白い四角形を描く。
fn draw_quad(dx: &Dx, corners: [VectorD; 4]) -> Result<(), Error> {
    draw_quad_with(dx, corners, WHITE, None, false)
}

fn draw_quad_with(
    dx: &Dx,
    corners: [VectorD; 4],
    diffuse: Rgba,
    graph: Option<&Graph>,
    trans: bool,
) -> Result<(), Error> {
    let mut vertices = corners.map(|corner| vertex(corner, FACING, diffuse));
    for (vertex, uv) in vertices
        .iter_mut()
        .zip([(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)])
    {
        vertex.uv = uv;
    }
    dx.draw_polygon_indexed_3d(&vertices, &QUAD, graph, trans)
}

fn make_map(dx: &Dx) -> ShadowMap {
    let map = dx.make_shadow_map(SIZE, SIZE).unwrap();
    dx.set_shadow_map_light_direction(&map, DIRECTION).unwrap();
    dx.set_shadow_map_draw_area(&map, AREA.0, AREA.1).unwrap();
    map
}

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx
}

/// シャドウマップの画素の期待値。
enum Recorded {
    /// 深度と、頂点の位置の丸めで深度がずれる幅の上限。
    Depth(f64, f64),
    /// 何も描かれず、最も奥の深度のままになる。
    Empty,
    /// 図形の縁に近く、描かれるかを決められない。
    Edge,
}

/// 長方形`[左上, 右上, 左下, 右下]`の面の深度を、射影後の座標から求める関数を返す。
fn plane_depth(view: LightView, [a, b, c, _]: [VectorD; 4]) -> impl Fn(f64, f64) -> Recorded {
    let (u, w) = (b - a, c - a);
    assert!(u.dot(w).abs() < 1e-9, "長方形にする");
    let normal = u.cross(w);
    move |x, y| {
        // 光の向きの直線と、面の交点を求める。
        let depth = |x: f64, y: f64| {
            let start = view.unproject([x, y, 0.0]);
            let step = view.unproject([x, y, 1.0]) - start;
            (a - start).dot(normal) / step.dot(normal)
        };
        let z = depth(x, y);
        let hit = view.unproject([x, y, z]);
        // 縁の内側を正とする、縁までの距離。面の大きさを1とする。
        let distance = [u, w]
            .map(|axis| {
                let value = (hit - a).dot(axis) / axis.square_size();
                value.min(1.0 - value)
            })
            .into_iter()
            .fold(f64::MAX, f64::min);
        // 頂点の位置は、画素の256分の1の単位に丸められる。1画素は、面の大きさの50分の1より小さい。
        if distance.abs() < 1.0 / 50.0 / 256.0 * 2.0 {
            Recorded::Edge
        } else if distance > 0.0 {
            // Direct3D 11の仕様では、頂点のXとYの位置は、画素の256分の1の単位に丸められ、面が最大でその半分だけずれる。
            let pixel = 2.0 / f64::from(SIZE);
            let slope = (depth(x + pixel, y) - z).abs() + (depth(x, y + pixel) - z).abs();
            Recorded::Depth(z, slope / 256.0 / 2.0)
        } else {
            Recorded::Empty
        }
    }
}

/// シャドウマップのすべての画素が、`expected`(射影後の座標から求める期待値)になることを確かめる。
#[track_caller]
fn assert_depths(dx: &Dx, map: &ShadowMap, expected: impl Fn(f64, f64) -> Recorded) {
    let depths = read_back_shadow_map(dx, map).unwrap();
    assert_eq!(depths.len(), (SIZE * SIZE) as usize);
    let mut count = [0; 3];
    for (i, &actual) in depths.iter().enumerate() {
        let (x, y) = (i as u32 % SIZE, i as u32 / SIZE);
        let (px, py) = LightView::pixel_center(SIZE, x, y);
        let kind = match expected(px, py) {
            Recorded::Depth(expected, shift) => {
                assert!(
                    (f64::from(actual) - expected).abs() <= DEPTH_TOLERANCE + shift,
                    "画素({x}, {y}) {actual} {expected}"
                );
                0
            }
            Recorded::Empty => {
                assert_eq!(actual, 1.0, "画素({x}, {y})");
                1
            }
            Recorded::Edge => 2,
        };
        count[kind] += 1;
    }
    assert!(
        count[0] > 1000 && count[1] > 1000 && count[2] < 50,
        "{count:?}"
    );
}

/// 影を落とす、傾いた四角形。
fn tilted_quad() -> [VectorD; 4] {
    // 長方形にするため、直交する2つの向きを使う。
    let (u, w) = (v(30.0, 4.0, 9.0), v(4.0, -30.0, 0.0));
    let origin = v(-14.1, 11.3, 37.0);
    [origin, origin + u, origin + w, origin + u + w]
}

#[test]
fn 射影の行列は光の向きと範囲から決まる() {
    let _lock = common::lock();
    let dx = init();
    let map = dx.make_shadow_map(16, 16).unwrap();
    assert_eq!(dx.shadow_map_view_projection_matrix(&map), Ok(None));

    let area = (v(-3.0, 5.0, 100.0), v(4.0, 25.0, 108.0));
    // 大小が逆の成分は入れ替える。
    dx.set_shadow_map_draw_area(&map, v(4.0, 5.0, 108.0), v(-3.0, 25.0, 100.0))
        .unwrap();
    let points = [
        area.0,
        area.1,
        v(0.0, 10.0, 104.0),
        v(-3.0, 25.0, 108.0),
        v(1000.0, -2000.0, 3000.0),
    ];
    let mut last = None;
    // 最初は、既定の向きの真下になる。
    for direction in [
        None,
        Some(v(0.3, -0.4, 0.8)),
        Some(v(-5.0, 2.0, -0.1)),
        Some(v(0.0, 7.0, 0.0)),
        // 真下に近く、横の向きの決め方が変わる境目の両側。
        Some(v(0.0, -1.0, 0.0003)),
        Some(v(0.0, -1.0, 0.0004)),
    ] {
        if let Some(direction) = direction {
            dx.set_shadow_map_light_direction(&map, direction).unwrap();
            // 描くまでは変わらない。
            assert_eq!(dx.shadow_map_view_projection_matrix(&map), Ok(last));
        }
        dx.shadow_map_draw(&map, || Ok(())).unwrap();
        last = dx.shadow_map_view_projection_matrix(&map).unwrap();
        let matrix = last.unwrap();
        let view = LightView::new(direction.unwrap_or(v(0.0, -1.0, 0.0)), &corners(area));
        for point in points {
            let actual = point.transform(&matrix);
            let expected = view.project(point);
            for (actual, expected) in [actual.x, actual.y, actual.z].into_iter().zip(expected) {
                let tolerance = 1e-9 * expected.abs().max(1.0);
                assert!(
                    (actual - expected).abs() < tolerance,
                    "{direction:?} {point:?} {actual} {expected}"
                );
            }
        }
        let w = [0, 1, 2, 3].map(|row| matrix.m[row][3]);
        assert_eq!(w, [0.0, 0.0, 0.0, 1.0]);
    }
    dx.end().unwrap();
}

#[test]
fn 範囲を設定しなければカメラに映る範囲を広げて使う() {
    let _lock = common::lock();
    let dx = init();
    let map = dx.make_shadow_map(16, 16).unwrap();
    dx.set_shadow_map_light_direction(&map, DIRECTION).unwrap();
    let area = Rect::new(4, 6, 50, 40);
    dx.set_draw_area(area);
    let check = |dx: &Dx| {
        let point = |x: i32, y: i32, z: f64| {
            let position = v(f64::from(x), f64::from(y), z);
            dx.conv_screen_pos_to_world_pos(position).unwrap()
        };
        let add_x = (point(area.right, 0, 1.0) - point(area.left, 0, 1.0)) * 0.5;
        let add_y = (point(0, area.top, 1.0) - point(0, area.bottom, 1.0)) * 0.5;
        let add_z = point(0, 0, 1.0) - point(0, 0, 0.0);
        let (l, t, r, b) = (area.left, area.top, area.right, area.bottom);
        let points = [
            point(l, t, 0.0) - add_z - add_x + add_y,
            point(r, t, 0.0) - add_z + add_x + add_y,
            point(l, b, 0.0) - add_z - add_x - add_y,
            point(r, b, 0.0) - add_z + add_x - add_y,
            point(l, t, 1.0) - add_x + add_y,
            point(r, t, 1.0) + add_x + add_y,
            point(l, b, 1.0) - add_x - add_y,
            point(r, b, 1.0) + add_x - add_y,
        ];
        let view = LightView::new(DIRECTION, &points);
        dx.shadow_map_draw(&map, || Ok(())).unwrap();
        let matrix = dx.shadow_map_view_projection_matrix(&map).unwrap().unwrap();
        for point in points {
            let actual = point.transform(&matrix);
            let expected = view.project(point);
            for (actual, expected) in [actual.x, actual.y, actual.z].into_iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-6, "{actual} {expected}");
            }
        }
        matrix
    };
    let first = check(&dx);
    dx.set_camera_near_far(10.0, 300.0).unwrap();
    dx.setup_camera_perspective(1.1).unwrap();
    dx.set_camera_position_and_angle(v(100.0, -40.0, 30.0), 0.4, -0.9, 0.2)
        .unwrap();
    let second = check(&dx);
    assert_ne!(first, second);

    // 設定した範囲は、取り消すまで使う。
    dx.set_shadow_map_draw_area(&map, AREA.0, AREA.1).unwrap();
    dx.shadow_map_draw(&map, || Ok(())).unwrap();
    let matrix = dx.shadow_map_view_projection_matrix(&map).unwrap().unwrap();
    assert_ne!(matrix, second);
    dx.reset_shadow_map_draw_area(&map).unwrap();
    // 設定していなくても、失敗しない。
    dx.reset_shadow_map_draw_area(&map).unwrap();
    check(&dx);
    dx.end().unwrap();
}

#[test]
fn 描いたものの深度を記録する() {
    let _lock = common::lock();
    for reversed_z in [false, true] {
        let dx = builder().use_reversed_z(reversed_z).init().unwrap();
        set_ortho_camera(&dx);
        let map = make_map(&dx);
        let quad = tilted_quad();
        dx.shadow_map_draw(&map, || draw_quad(&dx, quad)).unwrap();
        assert_depths(&dx, &map, plane_depth(LightView::standard(), quad));
        // 描き直すと、前の内容は残らない。手前の深度で覆った後でも、奥に描ける。
        fill_map(&dx, &map, 0.25);
        let quad = quad.map(|corner| corner + v(20.0, -10.0, 5.0));
        dx.shadow_map_draw(&map, || draw_quad(&dx, quad)).unwrap();
        assert_depths(&dx, &map, plane_depth(LightView::standard(), quad));
        dx.end().unwrap();
    }
}

#[test]
fn 縦と横の大きさが違うシャドウマップにも描ける() {
    let _lock = common::lock();
    let dx = init();
    let view = LightView::standard();
    let map = dx.make_shadow_map(64, 16).unwrap();
    dx.set_shadow_map_light_direction(&map, DIRECTION).unwrap();
    dx.set_shadow_map_draw_area(&map, AREA.0, AREA.1).unwrap();
    // 射影後の座標で、Xが-0.5から0.5、Yが-0.25から0.75の範囲。
    let quad = [(-0.5, 0.75), (0.5, 0.75), (-0.5, -0.25), (0.5, -0.25)]
        .map(|(x, y)| view.unproject([x, y, 0.25]));
    dx.shadow_map_draw(&map, || draw_quad(&dx, quad)).unwrap();
    let depths = read_back_shadow_map(&dx, &map).unwrap();
    for (i, depth) in depths.into_iter().enumerate() {
        let (x, y) = (i % 64, i / 64);
        let expected = if (16..48).contains(&x) && (2..10).contains(&y) {
            0.25
        } else {
            1.0
        };
        assert!(
            (f64::from(depth) - expected).abs() <= DEPTH_TOLERANCE,
            "({x}, {y})"
        );
    }
    dx.end().unwrap();
}

#[test]
fn 描く順序と設定によらず最も手前の深度を記録する() {
    let _lock = common::lock();
    let dx = init();
    let view = LightView::standard();
    let near = view.facing_quad((-0.2, 0.1), 0.31, 0.25);
    let far = view.facing_quad((0.1, 0.0), 0.31, 0.5);
    let expected = |x: f64, y: f64| {
        let inside = |cx: f64, cy: f64| (x - cx).abs() < 0.31 && (y - cy).abs() < 0.31;
        if inside(-0.2, 0.1) {
            Recorded::Depth(0.25, 0.0)
        } else if inside(0.1, 0.0) {
            Recorded::Depth(0.5, 0.0)
        } else {
            Recorded::Empty
        }
    };
    let map = make_map(&dx);
    let check = |reason: &str| {
        for order in [[near, far], [far, near]] {
            dx.shadow_map_draw(&map, || {
                draw_quad(&dx, order[0])?;
                draw_quad(&dx, order[1])
            })
            .unwrap();
            println!("{reason}");
            assert_depths(&dx, &map, expected);
        }
    };
    // 既定では、Zバッファを使わない。
    check("既定の設定");
    dx.set_use_z_buffer_3d(true);
    check("書き込まない設定");
    dx.set_write_z_buffer_3d(true);
    dx.set_z_buffer_cmp_type_3d(CmpType::Always);
    check("比べない設定");
    dx.set_z_bias_3d(100_000);
    check("Z値をずらす設定");
    dx.set_use_z_buffer_3d(false);

    // 色に関わる設定は影響しない。
    dx.set_draw_bright(10, 20, 30);
    dx.set_draw_add_color(50, 60, 70);
    dx.set_use_lighting(true);
    dx.set_fog_enable(true);
    dx.set_fog_mode(FogMode::Linear);
    dx.set_fog_start_end(0.0, 1.0).unwrap();
    dx.set_fog_color(200, 100, 50);
    dx.set_draw_3d_scale(0.5).unwrap();
    check("色の設定");
    for blend_mode in [
        BlendMode::Alpha,
        BlendMode::Add,
        BlendMode::MulAlpha,
        BlendMode::PmaAlpha,
    ] {
        dx.set_draw_blend_mode(blend_mode, 255);
        check(&format!("{blend_mode:?}"));
    }
    dx.end().unwrap();
}

#[test]
fn 不透明度が半分より小さい画素は影を落とさない() {
    let _lock = common::lock();
    let dx = init();
    let view = LightView::standard();
    let map = make_map(&dx);
    let quad = view.facing_quad((0.0, 0.0), 0.501, 0.25);
    let is_drawn = |diffuse: Rgba, graph: Option<&Graph>, trans: bool| {
        dx.shadow_map_draw(&map, || draw_quad_with(&dx, quad, diffuse, graph, trans))
            .unwrap();
        let depths = read_back_shadow_map(&dx, &map).unwrap();
        // 左半分と右半分の中央。
        [SIZE / 2 - SIZE / 8, SIZE / 2 + SIZE / 8].map(|x| {
            let depth = depths[(SIZE / 2 * SIZE + x) as usize];
            assert!(depth == 1.0 || (f64::from(depth) - 0.25).abs() <= DEPTH_TOLERANCE);
            depth != 1.0
        })
    };
    let graph = alpha_graph(&dx, 2, &[[255, 0, 0, 127], [255, 0, 0, 128]]);
    assert_eq!(is_drawn(WHITE, Some(&graph), true), [false, true]);
    // 透過しなければ、アルファによらない。
    assert_eq!(is_drawn(WHITE, Some(&graph), false), [true, true]);
    assert_eq!(is_drawn([255, 255, 255, 0], None, false), [true, true]);
    // 頂点のアルファも掛ける。
    assert_eq!(
        is_drawn([255, 255, 255, 250], Some(&graph), true),
        [false; 2]
    );
    assert_eq!(is_drawn([255, 255, 255, 127], None, true), [false; 2]);
    assert_eq!(is_drawn([255, 255, 255, 128], None, true), [true; 2]);
    // 色を変えないモードでも、影を落とす。
    dx.set_draw_blend_mode(BlendMode::DestColor, 255);
    assert_eq!(is_drawn(WHITE, None, false), [true; 2]);
    // ブレンドモードの値も掛ける。
    for blend_mode in [BlendMode::Alpha, BlendMode::MulAlpha] {
        dx.set_draw_blend_mode(blend_mode, 127);
        assert_eq!(is_drawn(WHITE, None, false), [false; 2], "{blend_mode:?}");
        dx.set_draw_blend_mode(blend_mode, 128);
        assert_eq!(is_drawn(WHITE, None, false), [true; 2], "{blend_mode:?}");
    }
    dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
    // アルファテストの設定も使う。
    dx.set_draw_alpha_test(Some((CmpType::Less, 200)));
    assert_eq!(is_drawn(WHITE, None, false), [false; 2]);
    let graph = alpha_graph(&dx, 2, &[[0, 0, 0, 199], [0, 0, 0, 201]]);
    assert_eq!(is_drawn(WHITE, Some(&graph), true), [true, false]);
    dx.end().unwrap();
}

/// 影を受ける床。カメラを向き、画面の全体に映る。
const FLOOR_Z: f64 = 80.0;

/// 影を落とす、カメラを向いた長方形の、左上と右下。
const OCCLUDER: ((f64, f64), (f64, f64)) = ((-20.3, 26.2), (3.6, 1.7));
const OCCLUDER_Z: f64 = 40.0;

fn draw_occluder(dx: &Dx, offset: VectorD) -> Result<(), Error> {
    let ((left, top), (right, bottom)) = OCCLUDER;
    draw_quad(
        dx,
        [(left, top), (right, top), (left, bottom), (right, bottom)]
            .map(|(x, y)| v(x, y, OCCLUDER_Z) + offset),
    )
}

/// 画面の全体を覆う床を描く。
fn draw_floor(dx: &Dx, offset: VectorD) -> Result<(), Error> {
    let (width, height) = (f64::from(WIDTH), f64::from(HEIGHT));
    let corners = [(0.0, 0.0), (width, 0.0), (0.0, height), (width, height)]
        .map(|(x, y)| ortho(x, y, FLOOR_Z) + offset);
    draw_quad_with(dx, corners, FLOOR_COLOR, None, false)
}

const FLOOR_COLOR: Rgba = [200, 150, 100, 255];

/// 床の画素から光源へ戻る直線が、影を落とす長方形を通るか。縁に近ければ`None`を返す。
fn in_shadow(x: u32, y: u32, direction: VectorD) -> Option<bool> {
    let floor = ortho(f64::from(x) + 0.5, f64::from(y) + 0.5, FLOOR_Z);
    let hit = floor - direction * ((FLOOR_Z - OCCLUDER_Z) / direction.z);
    let ((left, top), (right, bottom)) = OCCLUDER;
    // 縁の外側を正とする、縁までの距離。
    let distance = [left - hit.x, hit.x - right, bottom - hit.y, hit.y - top]
        .into_iter()
        .fold(f64::MIN, f64::max);
    // シャドウマップの1画素は、約0.6になる。線形補間を合わせた幅より大きい余裕を取る。
    (distance.abs() > 1.5).then_some(distance < 0.0)
}

const LIGHT_DIFFUSE: [f64; 3] = [0.8, 0.6, 0.7];
const LIGHT_SPECULAR: [f64; 3] = [0.5, 0.4, 0.3];
const LIGHT_AMBIENT: [f64; 3] = [0.2, 0.1, 0.3];
const POWER: f64 = 3.0;

fn colorf([r, g, b]: [f64; 3]) -> ColorF {
    ColorF::new(r as f32, g as f32, b as f32, 1.0)
}

/// `rate`は、影にならずに残る割合。
fn floor_color(direction: VectorD, rate: f64, light: f64) -> [f64; 3] {
    let source = -unit(direction);
    let cos = source.dot(FACING).max(0.0);
    let highlight = unit(source + FACING).dot(FACING).max(0.0).powf(POWER);
    let specular = [90.0, 130.0, 170.0];
    [0, 1, 2].map(|i| {
        let lit = LIGHT_DIFFUSE[i] * f64::from(FLOOR_COLOR[i]) * cos
            + LIGHT_SPECULAR[i] * specular[i] * highlight;
        (lit * rate + LIGHT_AMBIENT[i] * 255.0) * light
    })
}

/// 既定のライトを止め、色を`light`倍した平行光源を加える。
fn add_sun(dx: &Dx, direction: VectorD, light: f64) -> Light {
    dx.set_use_lighting(true);
    dx.set_light_enable(false);
    dx.set_material_param(MaterialParam {
        ambient: ColorF::new(1.0, 1.0, 1.0, 1.0),
        power: POWER as f32,
        ..Default::default()
    })
    .unwrap();
    let sun = dx.create_dir_light_handle(direction).unwrap();
    let scaled = |color: [f64; 3]| colorf(color.map(|value| value * light));
    dx.set_light_dif_color_handle(&sun, scaled(LIGHT_DIFFUSE))
        .unwrap();
    dx.set_light_spc_color_handle(&sun, scaled(LIGHT_SPECULAR))
        .unwrap();
    dx.set_light_amb_color_handle(&sun, scaled(LIGHT_AMBIENT))
        .unwrap();
    sun
}

#[track_caller]
fn assert_color(actual: Rgba, expected: [f64; 3], position: (u32, u32)) {
    assert_color_within(actual, expected, position, COLOR_TOLERANCE);
}

#[track_caller]
fn assert_color_within(actual: Rgba, expected: [f64; 3], (x, y): (u32, u32), tolerance: f64) {
    for i in 0..3 {
        let expected = expected[i].clamp(0.0, 255.0);
        assert!(
            (f64::from(actual[i]) - expected).abs() <= tolerance,
            "画素({x}, {y}) {actual:?} {expected:?}"
        );
    }
}

/// `expected`(影にならずに残る割合から求めた色)と比べ、影の画素と影でない画素の両方があったことを確かめる。
#[track_caller]
fn assert_shadow(
    image: &Image,
    direction: VectorD,
    tolerance: f64,
    expected: impl Fn(f64) -> [f64; 3],
) {
    let mut count = [0; 2];
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            if let Some(shadow) = in_shadow(x, y, direction) {
                let rate = f64::from(u8::from(!shadow));
                assert_color_within(image.pixel(x, y), expected(rate), (x, y), tolerance);
                count[usize::from(shadow)] += 1;
            }
        }
    }
    assert!(count.iter().all(|&count| count > 300), "{count:?}");
}

fn draw(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

#[test]
fn 影になる画素だけがライトの光を失い環境光は残る() {
    let _lock = common::lock();
    for (reversed_z, pixel_lighting) in [(false, true), (true, true), (false, false)] {
        let dx = builder().use_reversed_z(reversed_z).init().unwrap();
        set_ortho_camera(&dx);
        dx.set_use_pixel_lighting(pixel_lighting);
        let _sun = add_sun(&dx, DIRECTION, 1.0);
        let map = make_map(&dx);
        let floor = || draw_floor(&dx, ZERO);

        // 描いていないシャドウマップは、影を付けない。
        dx.set_use_shadow_map(0, Some(&map)).unwrap();
        let lit = draw(&dx, floor);
        assert_color(
            lit.pixel(20, 20),
            floor_color(DIRECTION, 1.0, 1.0),
            (20, 20),
        );

        // 光を遮るものと一緒に、影を受けるものも記録する。
        dx.shadow_map_draw(&map, || {
            draw_occluder(&dx, ZERO)?;
            floor()
        })
        .unwrap();
        let shadowed = draw(&dx, floor);
        assert_shadow(&shadowed, DIRECTION, COLOR_TOLERANCE, |rate| {
            floor_color(DIRECTION, rate, 1.0)
        });

        // 使う設定を外すと、影が消える。
        dx.set_use_shadow_map(0, None).unwrap();
        assert_eq!(draw(&dx, floor), lit);
        // ライトの計算をしなければ、影は付かない。
        dx.set_use_shadow_map(0, Some(&map)).unwrap();
        dx.set_use_lighting(false);
        assert_pixels(&draw(&dx, floor), |_, _| FLOOR_COLOR);
        dx.end().unwrap();
    }
}

#[test]
fn 透視投影と回転したカメラでも同じ位置が影になる() {
    let _lock = common::lock();
    let dx = init();
    let _sun = add_sun(&dx, DIRECTION, 1.0);
    let map = make_map(&dx);
    dx.shadow_map_draw(&map, || draw_occluder(&dx, ZERO))
        .unwrap();
    dx.set_use_shadow_map(1, Some(&map)).unwrap();

    set_perspective_camera(&dx, 1.0, 300.0);
    dx.set_use_lighting(true);
    dx.set_camera_position_and_angle(v(-5.0, 8.0, 40.0), 0.2, 0.3, 0.5)
        .unwrap();
    // 光沢は視点の位置で変わるので、使わない。
    dx.set_use_specular(false);
    let image = draw(&dx, || {
        draw_quad_with(
            &dx,
            [
                (-500.0, 500.0),
                (500.0, 500.0),
                (-500.0, -500.0),
                (500.0, -500.0),
            ]
            .map(|(x, y)| v(x, y, FLOOR_Z)),
            FLOOR_COLOR,
            None,
            false,
        )
    });
    let cos = -unit(DIRECTION).dot(FACING);
    let mut count = [0; 2];
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let on_screen = |z| {
                let position = v(f64::from(x) + 0.5, f64::from(y) + 0.5, z);
                dx.conv_screen_pos_to_world_pos(position).unwrap()
            };
            let (near, far) = (on_screen(0.0), on_screen(1.0));
            let floor = near + (far - near) * ((FLOOR_Z - near.z) / (far.z - near.z));
            assert!(floor.x.abs() < 500.0 && floor.y.abs() < 500.0);
            let hit = floor - DIRECTION * ((FLOOR_Z - OCCLUDER_Z) / DIRECTION.z);
            let ((left, top), (right, bottom)) = OCCLUDER;
            let distance = [left - hit.x, hit.x - right, bottom - hit.y, hit.y - top]
                .into_iter()
                .fold(f64::MIN, f64::max);
            if distance.abs() < 1.5 {
                continue;
            }
            let rate = f64::from(u8::from(distance > 0.0));
            count[usize::from(distance < 0.0)] += 1;
            let expected = [0, 1, 2].map(|i| {
                LIGHT_DIFFUSE[i] * f64::from(FLOOR_COLOR[i]) * cos * rate + LIGHT_AMBIENT[i] * 255.0
            });
            assert_color(image.pixel(x, y), expected, (x, y));
        }
    }
    assert!(count.iter().all(|&count| count > 100), "{count:?}");
    dx.end().unwrap();
}

#[test]
fn 原点から遠くても影がずれない() {
    let _lock = common::lock();
    let dx = init();
    let _sun = add_sun(&dx, DIRECTION, 1.0);
    let map = make_map(&dx);
    let render = |offset: VectorD| {
        dx.set_camera_position_and_target_up_vec_y(offset, offset + v(0.0, 0.0, 1.0))
            .unwrap();
        dx.set_shadow_map_draw_area(&map, AREA.0 + offset, AREA.1 + offset)
            .unwrap();
        dx.shadow_map_draw(&map, || draw_occluder(&dx, offset))
            .unwrap();
        dx.set_use_shadow_map(0, Some(&map)).unwrap();
        draw(&dx, || draw_floor(&dx, offset))
    };
    for offset in [ZERO, v(3e7, -2e7, 5e7), v(3e9, -2e9, 5e9)] {
        assert_shadow(&render(offset), DIRECTION, COLOR_TOLERANCE, |rate| {
            floor_color(DIRECTION, rate, 1.0)
        });
    }
    dx.end().unwrap();
}

/// 光に垂直な面で記録した範囲の全体を覆い、深度を`depth`にする。`depth`は、16ビットの小数で正確に表せる値にする。
fn fill_map(dx: &Dx, map: &ShadowMap, depth: f64) {
    let quad = LightView::standard().facing_quad((0.0, 0.0), 1.5, depth);
    dx.shadow_map_draw(map, || draw_quad(dx, quad)).unwrap();
    for actual in read_back_shadow_map(dx, map).unwrap() {
        assert!((f64::from(actual) - depth).abs() < 1e-6, "{actual} {depth}");
    }
}

/// 光源から見た深度が、画面の左端から右端まで、`start`から`end`まで変わる面を描く。
///
/// 返す関数は、画素の中心の深度を求める。
fn draw_slope(dx: &Dx, start: f64, end: f64) -> impl Fn(u32) -> f64 + use<> {
    let view = LightView::standard();
    let width = f64::from(WIDTH);
    // カメラから見た奥行きが1進むと、深度は`axes[2].z / size[2]`進む。
    let at = |x: f64, y: f64| {
        let base = ortho(x, y, 0.0);
        let depth = start + (end - start) * x / width;
        let z = (depth - view.project(base)[2]) * view.size[2] / view.axes[2].z;
        base + v(0.0, 0.0, z)
    };
    let height = f64::from(HEIGHT);
    let corners = [
        at(0.0, 0.0),
        at(width, 0.0),
        at(0.0, height),
        at(width, height),
    ];
    draw_quad_with(dx, corners, FLOOR_COLOR, None, false).unwrap();
    move |x| start + (end - start) * (f64::from(x) + 0.5) / width
}

/// 画面の全体に、光源から見た深度が0.5の面を描く。
fn draw_even(dx: &Dx) {
    let _ = draw_slope(dx, 0.5, 0.5);
}

/// 面の向きによらず一定の明るさになる、環境光と光沢のない光にする。
fn use_flat_light(dx: &Dx) -> Light {
    let light = add_sun(dx, DIRECTION, 1.0);
    dx.set_light_dif_color_handle(&light, ColorF::new(1.0, 1.0, 1.0, 1.0))
        .unwrap();
    dx.set_light_amb_color_handle(&light, ColorF::new(0.0, 0.0, 0.0, 0.0))
        .unwrap();
    dx.set_use_specular(false);
    dx.set_use_light_angle_attenuation(false);
    light
}

/// 影にならずに残る割合が`rate`の画素の色。
fn flat_color(rate: f64) -> [f64; 3] {
    [0, 1, 2].map(|i| f64::from(FLOOR_COLOR[i]) * rate)
}

#[test]
fn 影の濃さは深度の差で決まる() {
    let _lock = common::lock();
    let dx = init();
    let _light = use_flat_light(&dx);
    let map = make_map(&dx);
    fill_map(&dx, &map, 0.5);
    dx.set_use_shadow_map(0, Some(&map)).unwrap();
    // 設定しない間は、既定値の0.002と0.0007になる。
    for (adjust, gradation) in [
        (None, None),
        (Some(0.05), None),
        (Some(-0.1), Some(0.05)),
        (Some(0.0), Some(0.1)),
    ] {
        if let Some(adjust) = adjust {
            dx.set_shadow_map_adjust_depth(&map, adjust).unwrap();
        }
        if let Some(gradation) = gradation {
            dx.set_shadow_map_gradation_param(&map, gradation).unwrap();
        }
        let (adjust, gradation) = (
            f64::from(adjust.unwrap_or(0.002)),
            f64::from(gradation.unwrap_or(0.0007)),
        );
        clear(&dx, BACK);
        // 影になり始める深度と、完全に影になる深度が、画面の中に入る。
        let start = 0.5 + adjust;
        let depth = draw_slope(&dx, start - gradation * 0.5, start + gradation * 1.5);
        let image = screen(&dx);
        let mut middle = 0;
        for x in 0..WIDTH {
            let rate = rate(0.5, depth(x), adjust, gradation);
            middle += u32::from(rate > 0.05 && rate < 0.95);
            for y in 0..HEIGHT {
                assert_color(image.pixel(x, y), flat_color(rate), (x, y));
            }
        }
        // 滑らかに変わる途中の画素がある。
        assert!(middle > 20, "{adjust} {gradation}");
        assert_color(image.pixel(0, 0), flat_color(1.0), (0, 0));
        let last = WIDTH - 1;
        assert_color(image.pixel(last, 0), flat_color(0.0), (last, 0));
    }

    // 幅が0なら、途中の明るさがない。
    dx.set_shadow_map_adjust_depth(&map, 0.0).unwrap();
    dx.set_shadow_map_gradation_param(&map, 0.0).unwrap();
    clear(&dx, BACK);
    let depth = draw_slope(&dx, 0.3, 0.7);
    let image = screen(&dx);
    for x in 0..WIDTH {
        let rate = f64::from(u8::from(depth(x) < 0.5));
        for y in 0..HEIGHT {
            assert_color(image.pixel(x, y), flat_color(rate), (x, y));
        }
    }
    dx.end().unwrap();
}

#[test]
fn 記録した範囲の外は影にならない() {
    let _lock = common::lock();
    let dx = init();
    let _light = use_flat_light(&dx);
    let map = make_map(&dx);
    let view = LightView::standard();
    let quad = view.facing_quad((0.0, 0.0), 1.5, 0.0);
    dx.set_use_shadow_map(0, Some(&map)).unwrap();

    // 深度が0から1の外。すべての深度で影になる値を足す。
    dx.shadow_map_draw(&map, || Ok(())).unwrap();
    dx.set_shadow_map_adjust_depth(&map, -3.0).unwrap();
    // 面の全体が映るように、カメラを後ろへ動かす。
    dx.set_camera_position_and_target_up_vec_y(v(0.0, 0.0, -500.0), ZERO)
        .unwrap();
    dx.set_camera_near_far(1.0, 1000.0).unwrap();
    clear(&dx, BACK);
    let depth = draw_slope(&dx, -0.2, 1.3);
    let image = screen(&dx);
    let mut count = [0; 3];
    for x in 0..WIDTH {
        for y in 0..HEIGHT {
            let base = ortho(f64::from(x) + 0.5, f64::from(y) + 0.5, 0.0);
            let to_z = |z: f64| view.project(base + v(0.0, 0.0, z));
            let per_z = to_z(1.0)[2] - to_z(0.0)[2];
            let [px, py, pz] = to_z((depth(x) - to_z(0.0)[2]) / per_z);
            let is_wide = px.abs() < 0.999 && py.abs() < 0.999;
            // 左右と上下の外は、次に調べる。
            if !is_wide {
                continue;
            }
            let rate = f64::from(u8::from(!(0.0..=1.0).contains(&pz)));
            assert_color(image.pixel(x, y), flat_color(rate), (x, y));
            count[if pz < 0.0 {
                0
            } else if pz > 1.0 {
                2
            } else {
                1
            }] += 1;
        }
    }
    assert!(count.iter().all(|&count| count > 100), "{count:?}");
    set_ortho_camera(&dx);
    dx.set_use_lighting(true);

    // 左右と上下の外。
    let small = (v(-11.2, -9.3, 70.0), v(13.4, 7.6, 90.0));
    dx.set_shadow_map_draw_area(&map, small.0, small.1).unwrap();
    dx.shadow_map_draw(&map, || draw_quad(&dx, quad)).unwrap();
    let view = LightView::new(DIRECTION, &corners(small));
    let image = draw(&dx, || draw_floor(&dx, ZERO));
    let mut count = [0; 2];
    let mut skipped = 0;
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let floor = ortho(f64::from(x) + 0.5, f64::from(y) + 0.5, FLOOR_Z);
            let [px, py, pz] = view.project(floor);
            // 境目にある画素は、`f32`の計算の誤差で、どちらになるかが決まらない。
            if (px.abs() - 1.0).abs() < 1e-4 || (py.abs() - 1.0).abs() < 1e-4 {
                skipped += 1;
                continue;
            }
            let is_outside = px.abs() > 1.0 || py.abs() > 1.0 || !(0.0..=1.0).contains(&pz);
            count[usize::from(is_outside)] += 1;
            let rate = f64::from(u8::from(is_outside));
            assert_color(image.pixel(x, y), flat_color(rate), (x, y));
        }
    }
    assert!(skipped < 5, "{skipped}");
    assert!(count.iter().all(|&count| count > 100), "{count:?}");
    dx.end().unwrap();
}

#[test]
fn 三つのシャドウマップをライトごとに選んで使う() {
    let _lock = common::lock();
    let dx = init();
    // 既定のライトも使う。6つのライトの色を変え、どのライトが影になったかを区別する。
    let mut lights: Vec<_> = (0..5).map(|_| use_flat_light(&dx)).collect();
    dx.set_light_enable(true);
    dx.set_light_dif_color(ColorF::new(0.0, 0.0, 0.0, 0.0))
        .unwrap();
    dx.set_light_amb_color(ColorF::new(0.0, 0.0, 0.0, 0.0))
        .unwrap();
    // 位置を持つ光にも、同じ影が付く。
    let far = LightRangeAtten {
        range: 1e6,
        atten0: 1.0,
        atten1: 0.0,
        atten2: 0.0,
    };
    lights[3] = dx
        .create_spot_light_handle(v(0.0, 0.0, -1000.0), v(0.0, 0.0, 1.0), 3.0, 2.5, far)
        .unwrap();
    lights[4] = dx
        .create_point_light_handle(v(0.0, 0.0, -1000.0), far)
        .unwrap();
    let black = ColorF::new(0.0, 0.0, 0.0, 0.0);
    for light in &lights {
        dx.set_light_amb_color_handle(light, black).unwrap();
        dx.set_light_dif_color_handle(light, black).unwrap();
    }
    let set_color = |index: usize, color: ColorF| match index {
        0 => dx.set_light_dif_color(color).unwrap(),
        _ => dx
            .set_light_dif_color_handle(&lights[index - 1], color)
            .unwrap(),
    };
    let set_use = |index: usize, slot: usize, flag: bool| match index {
        0 => dx.set_light_use_shadow_map(slot, flag).unwrap(),
        _ => dx
            .set_light_use_shadow_map_handle(&lights[index - 1], slot, flag)
            .unwrap(),
    };

    // それぞれの深度の差から、違う濃さの影ができる。
    let maps: [ShadowMap; 3] = std::array::from_fn(|_| make_map(&dx));
    let settings = [(0.25, 0.7), (0.375, 0.3), (0.4375, 0.1)];
    let rates = settings.map(|(depth, gradation)| {
        let rate = rate(depth, 0.5, 0.0, gradation);
        assert!(rate > 0.05 && rate < 0.9, "{rate}");
        rate
    });
    for ((slot, map), (depth, gradation)) in maps.iter().enumerate().zip(settings) {
        fill_map(&dx, map, depth);
        dx.set_shadow_map_adjust_depth(map, 0.0).unwrap();
        dx.set_shadow_map_gradation_param(map, gradation as f32)
            .unwrap();
        dx.set_use_shadow_map(slot, Some(map)).unwrap();
    }
    let render = || {
        clear(&dx, BACK);
        draw_even(&dx);
        screen(&dx).pixel(20, 20)
    };
    let white = ColorF::new(1.0, 1.0, 1.0, 1.0);
    for light in 0..6 {
        set_color(light, white);
        for flags in 0..8 {
            let used = [0, 1, 2].map(|slot| flags >> slot & 1 == 1);
            // 既定では、すべてのシャドウマップの影が付く。
            let used = if flags == 0 {
                [true; 3]
            } else {
                let used = used.map(|used| !used);
                for (slot, flag) in used.into_iter().enumerate() {
                    set_use(light, slot, flag);
                }
                used
            };
            let rate: f64 = (rates.iter().zip(used))
                .map(|(rate, used)| if used { *rate } else { 1.0 })
                .product();
            assert_color(render(), flat_color(rate), (light as u32, flags));
        }
        // 後のライトの試験に、このライトを使わない。すべての影を外したままにして、設定がライトごとであることも確かめる。
        set_color(light, black);
    }
    // 先に使うライトを止めると、後のライトの順番が変わる。設定は、ライトとともに移る。
    set_color(5, white);
    set_use(5, 1, true);
    for light in &lights[..2] {
        dx.set_light_enable_handle(light, false).unwrap();
    }
    assert_color(render(), flat_color(rates[1]), (6, 0));

    // 使うシャドウマップの番号を変えると、番号ごとの設定が効く。
    dx.set_use_shadow_map(1, None).unwrap();
    assert_color(render(), flat_color(1.0), (6, 1));
    dx.set_use_shadow_map(1, Some(&maps[0])).unwrap();
    assert_color(render(), flat_color(rates[0]), (6, 2));
    dx.end().unwrap();
}

/// 原典の`GraphFilter`の`DX_GRAPH_FILTER_GAUSS`と同じ重みで、画素の幅を8、値を`param`として、1つの向きにぼかす。
///
/// 中央の画素と、両側の2画素ずつの組の平均を足す。`(dx, dy)`は、ぼかす向き。画像の外は、縁の画素とみなす。
fn blur(values: &[f64], param: f64, (dx, dy): (i32, i32)) -> Vec<f64> {
    let weights = [0.0_f64, 1.0, 2.0, 3.0].map(|i| (-0.5 * i * i / (param / 100.0)).exp());
    let total = weights[0] + 2.0 * weights[1..].iter().sum::<f64>();
    let size = SIZE as i32;
    (0..size * size)
        .map(|i| {
            let at = |distance: i32| {
                let x = (i % size + dx * distance).clamp(0, size - 1);
                let y = (i / size + dy * distance).clamp(0, size - 1);
                values[(y * size + x) as usize]
            };
            let pairs = (1..4).map(|index| {
                let pair = |sign: i32| (at(sign * (index * 2 - 1)) + at(sign * index * 2)) / 2.0;
                (pair(1) + pair(-1)) * weights[index as usize]
            });
            (at(0) * weights[0] + pairs.sum::<f64>()) / total
        })
        .collect()
}

#[test]
fn ぼかしの強さを設定すると描き終えた後にぼかす() {
    let _lock = common::lock();
    let dx = init();
    let map = make_map(&dx);
    let view = LightView::standard();
    // シャドウマップの縁にも掛かる図形にする。
    let quads = [
        view.facing_quad((-0.8, 0.7), 0.41, 0.25),
        view.facing_quad((0.3, -0.2), 0.03, 0.5),
    ];
    let draw = || {
        dx.shadow_map_draw(&map, || {
            quads.iter().try_for_each(|&quad| draw_quad(&dx, quad))
        })
        .unwrap();
        let depths = read_back_shadow_map(&dx, &map).unwrap();
        depths.into_iter().map(f64::from).collect::<Vec<_>>()
    };
    let sharp = draw();
    for param in [100, 1000] {
        dx.set_shadow_map_blur_param(&map, param).unwrap();
        let expected = blur(&sharp, f64::from(param), (1, 0));
        let expected = blur(&expected, f64::from(param), (0, 1));
        let actual = draw();
        let mut changed = 0;
        for (i, (actual, expected)) in actual.iter().zip(&expected).enumerate() {
            // 途中の結果と最後の結果の、2回の変換の誤差。線形補間の位置の誤差(1/256画素)で、両側の組の
            // それぞれが、差の最大値0.75の1/256までずれる。
            let tolerance = DEPTH_TOLERANCE * 2.0 + 0.75 / 256.0 * 2.0;
            assert!(
                (actual - expected).abs() <= tolerance,
                "{i} {actual} {expected}"
            );
            changed += usize::from((expected - sharp[i]).abs() > 0.05);
        }
        assert!(changed > 200, "{changed}");
        assert_ne!(actual, sharp);
    }
    // 0に戻すと、ぼかさない。
    dx.set_shadow_map_blur_param(&map, 0).unwrap();
    assert_eq!(draw(), sharp);
    dx.end().unwrap();
}

#[test]
fn ぼかしは描画の設定と描画先を変えない() {
    let _lock = common::lock();
    let dx = init();
    clear(&dx, BACK);
    let map = make_map(&dx);
    dx.set_shadow_map_blur_param(&map, 500).unwrap();
    dx.shadow_map_draw(&map, || draw_occluder(&dx, ZERO))
        .unwrap();
    assert_pixels(&screen(&dx), |_, _| BACK);
    dx.draw_line((0, 0), (10, 0), color(WHITE), 1).unwrap();
    assert_eq!(screen(&dx).pixel(5, 0), WHITE);
    dx.end().unwrap();
}

/// 描画先、カメラ、行列、描く範囲。
fn settings(dx: &Dx) -> (String, (u32, u32), [MatrixD; 4], Rect) {
    (
        format!("{:?}", dx.draw_screen()),
        dx.draw_screen_size(),
        [
            dx.transform_to_world_matrix(),
            dx.transform_to_view_matrix(),
            dx.transform_to_projection_matrix(),
            dx.transform_to_viewport_matrix(),
        ],
        dx.draw_area(),
    )
}

#[test]
fn 描き終えると失敗してもパニックしても元の状態に戻る() {
    let _lock = common::lock();
    let dx = init();
    let graph = dx.make_screen(40, 30, true).unwrap();
    let map = make_map(&dx);
    for target in [DrawScreen::Back, DrawScreen::Graph(graph.clone())] {
        dx.set_draw_screen(target.clone()).unwrap();
        clear(&dx, BACK);
        dx.set_camera_position_and_angle(v(1.0, 2.0, 3.0), 0.1, 0.2, 0.3)
            .unwrap();
        dx.set_camera_screen_center(12.0, 13.0).unwrap();
        dx.set_draw_3d_scale(1.5).unwrap();
        let world = MatrixD::translation(v(4.0, 5.0, 6.0));
        dx.set_transform_to_world(world).unwrap();
        dx.set_draw_area(Rect::new(1, 2, 30, 20));
        let before = settings(&dx);

        let inside = || {
            assert_eq!(format!("{:?}", dx.draw_screen()), format!("{target:?}"));
            assert_eq!(dx.draw_screen_size(), (SIZE, SIZE));
            assert_eq!(dx.draw_area(), Rect::new(0, 0, SIZE as i32, SIZE as i32));
            assert_eq!(dx.transform_to_world_matrix(), MatrixD::IDENTITY);
            // カメラに当たる行列を掛けると、`shadow_map_view_projection_matrix`になる。
            let matrix = dx.transform_to_view_matrix() * dx.transform_to_projection_matrix();
            assert_eq!(dx.shadow_map_view_projection_matrix(&map), Ok(Some(matrix)));
            dx.set_draw_area(Rect::new(0, 0, 100, 100));
            dx.set_transform_to_world(world).unwrap();
            assert_eq!(dx.transform_to_world_matrix(), world);
            draw_occluder(&dx, ZERO)
        };
        dx.shadow_map_draw(&map, inside).unwrap();
        assert_eq!(settings(&dx), before);

        // `draw`のエラーを、そのまま返す。
        let error = Error::Graphics(GraphicsError::OutputNotFound);
        let result = dx.shadow_map_draw(&map, || {
            inside()?;
            Err(error.clone())
        });
        assert_eq!(result, Err(error));
        assert_eq!(settings(&dx), before);

        let result = catch_unwind(AssertUnwindSafe(|| {
            let _ = dx.shadow_map_draw(&map, || {
                inside()?;
                panic!("試験のためのパニック");
            });
        }));
        assert!(result.is_err());
        assert_eq!(settings(&dx), before);

        // パニックで描かれなかったものは、描画先に残らない。
        let quad = LightView::standard().facing_quad((0.0, 0.0), 1.5, 0.25);
        let result = catch_unwind(AssertUnwindSafe(|| {
            let _ = dx.shadow_map_draw(&map, || {
                draw_quad(&dx, quad)?;
                panic!("試験のためのパニック");
            });
        }));
        assert!(result.is_err());
        dx.set_draw_area(Rect::new(0, 0, 40, 30));
        let image = match &target {
            DrawScreen::Graph(graph) => read_back_graph(&dx, graph, 0).unwrap(),
            _ => screen(&dx),
        };
        assert_pixels(&image, |_, _| BACK);
        // 続けて描ける。
        dx.shadow_map_draw(&map, || Ok(())).unwrap();
        dx.draw_pixel((3, 4), color(WHITE)).unwrap();
        dx.set_draw_screen(DrawScreen::Back).unwrap();
    }
    assert_eq!(read_back_graph(&dx, &graph, 0).unwrap().pixel(3, 4), WHITE);
    dx.end().unwrap();
}

#[test]
fn ワールド行列とカリングを使って描く() {
    let _lock = common::lock();
    let dx = init();
    let map = make_map(&dx);
    let quad = tilted_quad();
    let offset = v(7.0, -8.0, 9.0);
    dx.shadow_map_draw(&map, || {
        dx.set_transform_to_world(MatrixD::translation(offset))?;
        draw_quad(&dx, quad.map(|corner| corner - offset))
    })
    .unwrap();
    let expected = plane_depth(LightView::standard(), quad);
    assert_depths(&dx, &map, &expected);

    // 光源から見て、頂点が時計回りに並ぶ面が表になる。
    dx.set_use_back_culling(dxrust::Culling::Left);
    dx.shadow_map_draw(&map, || draw_quad(&dx, quad)).unwrap();
    assert_depths(&dx, &map, &expected);
    dx.set_use_back_culling(dxrust::Culling::Right);
    dx.shadow_map_draw(&map, || draw_quad(&dx, quad)).unwrap();
    let depths = read_back_shadow_map(&dx, &map).unwrap();
    assert!(depths.into_iter().all(|depth| depth == 1.0));
    dx.end().unwrap();
}

#[test]
fn 線と点とビルボードも影を落とす() {
    let _lock = common::lock();
    let dx = init();
    let map = make_map(&dx);
    let view = LightView::standard();
    let at = |x: f64, y: f64| {
        let (px, py) = LightView::pixel_center(SIZE, 100, 60);
        let pixel = 2.0 / f64::from(SIZE);
        view.unproject([px + x * pixel, py - y * pixel, 0.375])
    };
    let graph = opaque_graph(&dx, 1, &[BACK]);
    type Draw<'a> = Box<dyn Fn() -> Result<(), Error> + 'a>;
    let cases: [(&str, u32, Draw<'_>); 3] = [
        (
            "点",
            0,
            Box::new(|| dx.draw_pixel_3d(at(0.0, 0.0), color(BACK))),
        ),
        (
            "線",
            2,
            Box::new(|| dx.draw_line_3d(at(-3.2, 0.0), at(3.2, 0.0), color(BACK))),
        ),
        (
            "ビルボード",
            2,
            Box::new(|| {
                let style = BillboardStyle {
                    size: (view.size[0] / f64::from(SIZE) * 8.0) as f32,
                    ..Default::default()
                };
                dx.draw_billboard_3d(at(0.0, 0.0), &style, &graph, false)
            }),
        ),
    ];
    for (name, reach, draw) in cases {
        dx.shadow_map_draw(&map, &*draw).unwrap();
        let depths = read_back_shadow_map(&dx, &map).unwrap();
        for x in 100 - reach..=100 + reach {
            let depth = f64::from(depths[(60 * SIZE + x) as usize]);
            assert!(
                (depth - 0.375).abs() <= DEPTH_TOLERANCE,
                "{name} {x} {depth}"
            );
        }
        for (x, y) in [(90, 60), (110, 60), (100, 50), (100, 80)] {
            assert_eq!(depths[(y * SIZE + x) as usize], 1.0, "{name} ({x}, {y})");
        }
    }
    dx.end().unwrap();
}

#[test]
fn 使っている間に描き直しても先に描いたものの影は変わらない() {
    let _lock = common::lock();
    let dx = init();
    let _light = use_flat_light(&dx);
    let map = make_map(&dx);
    fill_map(&dx, &map, 0.25);
    dx.set_use_shadow_map(0, Some(&map)).unwrap();
    clear(&dx, BACK);
    dx.set_draw_area(Rect::new(0, 0, 32, 48));
    draw_even(&dx);
    // 内容だけを変える。射影は変わらないので、シェーダーに渡す値は同じになる。
    dx.shadow_map_draw(&map, || Ok(())).unwrap();
    dx.set_draw_area(Rect::new(32, 0, 64, 48));
    draw_even(&dx);
    let image = screen(&dx);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let rate = if x < 32 { 0.0 } else { 1.0 };
            assert_color(image.pixel(x, y), flat_color(rate), (x, y));
        }
    }
    dx.end().unwrap();
}

#[test]
fn 影を付ける設定を変えても先に描いたものは変わらない() {
    let _lock = common::lock();
    let dx = init();
    let _light = use_flat_light(&dx);
    let maps = [0.25, 1.0].map(|depth| {
        let map = make_map(&dx);
        fill_map(&dx, &map, depth);
        map
    });
    clear(&dx, BACK);
    type Change<'a> = Box<dyn Fn() + 'a>;
    let changes: [(f64, Change<'_>); 5] = [
        (
            0.0,
            Box::new(|| dx.set_use_shadow_map(0, Some(&maps[0])).unwrap()),
        ),
        (
            1.0,
            Box::new(|| dx.set_use_shadow_map(0, Some(&maps[1])).unwrap()),
        ),
        (
            0.0,
            Box::new(|| dx.set_use_shadow_map(2, Some(&maps[0])).unwrap()),
        ),
        (
            1.0,
            Box::new(|| dx.set_shadow_map_adjust_depth(&maps[0], 0.5).unwrap()),
        ),
        (1.0, Box::new(|| dx.set_use_shadow_map(2, None).unwrap())),
    ];
    for (i, (_, change)) in changes.iter().enumerate() {
        change();
        let left = i as i32 * 10;
        dx.set_draw_area(Rect::new(left, 0, left + 10, 48));
        draw_even(&dx);
    }
    let image = screen(&dx);
    for (i, (rate, _)) in changes.iter().enumerate() {
        let x = i as u32 * 10 + 5;
        assert_color(image.pixel(x, 20), flat_color(*rate), (x, 20));
    }
    drop(changes);
    dx.end().unwrap();
}

#[test]
fn 描いている間に使えない関数はエラーになり内容を変えない() {
    let _lock = common::lock();
    let dx = init();
    let map = make_map(&dx);
    let other = make_map(&dx);
    let graph = dx.make_screen(8, 8, false).unwrap();
    let drawing = Err(Error::Graphics(GraphicsError::ShadowMapDrawing));
    // 奥のものを後に描いても、手前の深度が残る。
    let quad = tilted_quad();
    let behind = quad.map(|corner| corner + unit(DIRECTION) * 10.0);
    let rota_style = RotaGraphStyle::default();
    let camera = (
        dx.camera_position(),
        (dx.camera_near(), dx.camera_far()),
        dx.camera_dot_aspect(),
    );
    dx.set_use_set_draw_screen_setting_reset(false);
    shader::use_pixel_shader(&dx, "float4 main() : SV_Target { return 0.0; }");
    let vertices = [(0.0, 0.0), (90.0, 0.0), (0.0, 90.0)].map(|(x, y)| Vertex2d {
        position: Vector::new(x, y, 0.0),
        rhw: 1.0,
        diffuse: color(WHITE),
        uv: (0.0, 0.0),
    });
    let user_screen = BaseImage::new(WIDTH, HEIGHT, ColorData::XRGB8).unwrap();
    dx.shadow_map_draw(&map, || {
        draw_quad(&dx, quad)?;
        let results = [
            ("shadow_map_draw", dx.shadow_map_draw(&map, || Ok(()))),
            ("shadow_map_draw", dx.shadow_map_draw(&other, || Ok(()))),
            ("set_draw_screen", dx.set_draw_screen(&graph)),
            ("set_draw_screen", dx.set_draw_screen(DrawScreen::Back)),
            ("clear_draw_screen", dx.clear_draw_screen()),
            (
                "clear_draw_screen_rect",
                dx.clear_draw_screen_rect(Rect::new(0, 0, 9, 9)),
            ),
            (
                "clear_draw_screen_z_buffer",
                dx.clear_draw_screen_z_buffer(),
            ),
            (
                "clear_draw_screen_z_buffer_rect",
                dx.clear_draw_screen_z_buffer_rect(Rect::new(0, 0, 256, 256)),
            ),
            ("screen_flip", dx.screen_flip()),
            (
                "screen_flip_user_screen_image",
                dx.screen_flip_user_screen_image(&user_screen),
            ),
            (
                "set_render_target_to_shader",
                dx.set_render_target_to_shader(0, Some((&graph).into())),
            ),
            ("set_graph_mode", dx.set_graph_mode(100, 100).map(drop)),
            (
                "draw_box",
                dx.draw_box(Rect::new(0, 0, 90, 90), color(WHITE), ShapeStyle::Fill),
            ),
            ("draw_line", dx.draw_line((0, 0), (90, 90), color(WHITE), 1)),
            ("draw_pixel", dx.draw_pixel((1, 1), color(WHITE))),
            ("draw_graph", dx.draw_graph(0, 0, &graph, false)),
            ("draw_with_user_shader", shader::try_draw(&dx)),
            (
                "draw_rota_graph",
                dx.draw_rota_graph(9, 9, &rota_style, &graph, false),
            ),
            (
                "draw_polygon_2d",
                dx.draw_polygon_2d(&vertices, None, false),
            ),
            (
                "test_draw_shadow_map",
                dx.test_draw_shadow_map(&other, 0, 0, 9, 9),
            ),
            (
                "set_camera",
                dx.set_camera_position_and_target_up_vec_y(ZERO, v(1.0, 0.0, 0.0)),
            ),
            ("setup_camera_ortho", dx.setup_camera_ortho(3.0)),
            ("setup_camera_perspective", dx.setup_camera_perspective(1.0)),
            ("set_camera_near_far", dx.set_camera_near_far(5.0, 77.0)),
            ("set_camera_dot_aspect", dx.set_camera_dot_aspect(2.0)),
            (
                "set_transform_to_view",
                dx.set_transform_to_view(MatrixD::IDENTITY),
            ),
            (
                "set_transform_to_projection",
                dx.set_transform_to_projection(MatrixD::IDENTITY),
            ),
            (
                "set_transform_to_viewport",
                dx.set_transform_to_viewport(MatrixD::IDENTITY),
            ),
            (
                "set_camera_screen_center",
                dx.set_camera_screen_center(0.0, 0.0),
            ),
            ("set_draw_3d_scale", dx.set_draw_3d_scale(2.0)),
            ("set_draw_3d_scale", dx.set_draw_3d_scale(1.0)),
            ("set_def_transform_matrix", dx.set_def_transform_matrix()),
        ];
        for (name, result) in results {
            assert_eq!(result, drawing, "{name}");
        }
        // ワールド行列の設定は使え、ほかの理由の失敗も伝わる。
        let mut matrix = MatrixD::IDENTITY;
        matrix.m[0][0] = f64::NAN;
        assert_invalid(dx.set_transform_to_world(matrix), "matrix");
        assert_eq!(dx.transform_to_world_matrix(), MatrixD::IDENTITY);
        draw_quad(&dx, behind)
    })
    .unwrap();
    // 失敗した関数は、何も変えない。
    let front = plane_depth(LightView::standard(), quad);
    let back = plane_depth(LightView::standard(), behind);
    assert_depths(&dx, &map, |x, y| match (front(x, y), back(x, y)) {
        (Recorded::Empty, back) => back,
        (front, _) => front,
    });
    assert_eq!(
        (
            dx.camera_position(),
            (dx.camera_near(), dx.camera_far()),
            dx.camera_dot_aspect()
        ),
        camera
    );
    assert_eq!(dx.shadow_map_view_projection_matrix(&other), Ok(None));
    // 描き終えれば使える。
    dx.set_draw_screen(&graph).unwrap();
    dx.screen_flip().unwrap();
    dx.end().unwrap();
}

#[test]
fn 描いている間に作った画像と描画先の画像を使える() {
    let _lock = common::lock();
    let dx = init();
    let map = make_map(&dx);
    let quad = LightView::standard().facing_quad((0.0, 0.0), 0.501, 0.25);
    // 左半分だけが透明な、描画先の画像。
    let target = dx.make_screen(2, 1, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    dx.draw_pixel((1, 0), color(WHITE)).unwrap();
    for make in [false, true] {
        dx.shadow_map_draw(&map, || {
            let graph = if make {
                alpha_graph(&dx, 2, &[[0; 4], WHITE])
            } else {
                target.clone()
            };
            draw_quad_with(&dx, quad, WHITE, Some(&graph), true)
        })
        .unwrap();
        let depths = read_back_shadow_map(&dx, &map).unwrap();
        let at = |x: u32| depths[(SIZE / 2 * SIZE + x) as usize];
        assert_eq!(at(SIZE / 2 - SIZE / 8), 1.0, "{make}");
        assert!((at(SIZE / 2 + SIZE / 8) - 0.25).abs() < 1e-3, "{make}");
    }
    dx.end().unwrap();
}

#[test]
fn 描画に使うzバッファを変えない() {
    let _lock = common::lock();
    let dx = init();
    let map = make_map(&dx);
    // シャドウマップと同じ大きさの、専用のZバッファを持つ画像。
    let graph = dx.make_screen(SIZE, SIZE, false).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    dx.set_draw_z_buffer(Some(&graph)).unwrap();
    dx.clear_draw_screen().unwrap();
    let before = read_back_z_buffer(&dx).unwrap().unwrap();
    let quad = tilted_quad();
    dx.shadow_map_draw(&map, || draw_quad(&dx, quad)).unwrap();
    assert_eq!(read_back_z_buffer(&dx).unwrap().unwrap(), before);
    assert_depths(&dx, &map, plane_depth(LightView::standard(), quad));
    dx.end().unwrap();
}

#[test]
fn 破棄しても使う設定の間は影が付く() {
    let _lock = common::lock();
    let dx = init();
    let _light = use_flat_light(&dx);
    assert_eq!(dx.handle_num(HandleType::ShadowMap), 0);
    let map = make_map(&dx);
    let copy = map.clone();
    assert_eq!(map, copy);
    assert_ne!(map, make_map(&dx));
    assert_eq!(dx.handle_num(HandleType::ShadowMap), 1);
    assert_eq!(
        format!("{map:?}"),
        format!("ShadowMap {{ width: {SIZE}, height: {SIZE}, .. }}")
    );
    fill_map(&dx, &map, 0.25);
    dx.set_use_shadow_map(2, Some(&map)).unwrap();
    drop((map, copy));
    assert_eq!(dx.handle_num(HandleType::ShadowMap), 1);
    clear(&dx, BACK);
    draw_even(&dx);
    assert_color(screen(&dx).pixel(9, 9), flat_color(0.0), (9, 9));
    dx.set_use_shadow_map(2, None).unwrap();
    assert_eq!(dx.handle_num(HandleType::ShadowMap), 0);
    // 先に描いたもののために残していた分も、解放する。
    assert_eq!(holds_shadow_map(&dx), Ok(false));
    draw_even(&dx);
    assert_color(screen(&dx).pixel(9, 9), flat_color(1.0), (9, 9));
    dx.end().unwrap();
}

#[test]
fn 内容を赤の濃さで描く() {
    let _lock = common::lock();
    let dx = init();
    let map = make_map(&dx);
    let view = LightView::standard();
    let quad = view.facing_quad((-0.5, 0.5), 0.5, 0.25);
    dx.shadow_map_draw(&map, || draw_quad(&dx, quad)).unwrap();
    // 輝度とカメラは影響しない。
    dx.set_draw_bright(1, 2, 3);
    clear(&dx, BACK);
    dx.test_draw_shadow_map(&map, 4, 2, 36, 26).unwrap();
    let image = screen(&dx);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let expected = match (x, y) {
                (4..20, 2..14) => [0.25 * 255.0, 0.0, 0.0],
                (4..36, 2..26) => [255.0, 0.0, 0.0],
                _ => [9.0, 8.0, 7.0],
            };
            assert_color(image.pixel(x, y), expected, (x, y));
        }
    }
    // ブレンドモードを使う。
    dx.set_draw_blend_mode(BlendMode::Add, 255);
    clear(&dx, [0, 10, 0, 255]);
    dx.test_draw_shadow_map(&map, 0, 0, 64, 48).unwrap();
    assert_eq!(screen(&dx).pixel(60, 40), [255, 10, 0, 255]);
    dx.end().unwrap();
}

#[track_caller]
fn assert_invalid(result: Result<(), Error>, expected: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name, .. })) => assert_eq!(name, expected),
        result => panic!("{result:?}"),
    }
}

#[test]
fn 不正な引数を拒否し設定を変えない() {
    let _lock = common::lock();
    let dx = init();
    for (width, height) in [(0, 16), (16, 0), (16385, 16), (16, 16385), (u32::MAX, 1)] {
        assert_eq!(
            dx.make_shadow_map(width, height),
            Err(Error::Core(CoreError::Image(ImageError::InvalidSize {
                width,
                height
            })))
        );
    }
    for (width, height) in [(1, 1), (16384, 1), (1, 16384)] {
        assert!(dx.make_shadow_map(width, height).is_ok());
    }

    let _light = use_flat_light(&dx);
    let map = make_map(&dx);
    fill_map(&dx, &map, 0.25);
    dx.set_use_shadow_map(0, Some(&map)).unwrap();
    let matrix = dx.shadow_map_view_projection_matrix(&map).unwrap();

    for direction in [ZERO, v(f64::NAN, 1.0, 0.0), v(0.0, f64::INFINITY, 0.0)] {
        assert_invalid(
            dx.set_shadow_map_light_direction(&map, direction),
            "direction",
        );
    }
    let one = v(1.0, 1.0, 1.0);
    let nan = v(0.0, 0.0, f64::NAN);
    assert_invalid(dx.set_shadow_map_draw_area(&map, nan, one), "min");
    assert_invalid(dx.set_shadow_map_draw_area(&map, one, nan), "max");
    for max in [
        v(1.0 + 9e-9, 2.0, 2.0),
        v(2.0, 1.0 + 9e-9, 2.0),
        v(2.0, 2.0, 1.0),
    ] {
        assert_invalid(dx.set_shadow_map_draw_area(&map, one, max), "min, max");
        assert_invalid(dx.set_shadow_map_draw_area(&map, max, one), "min, max");
    }
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_invalid(dx.set_shadow_map_adjust_depth(&map, value), "depth");
        assert_invalid(dx.set_shadow_map_gradation_param(&map, value), "depth");
    }
    assert_invalid(dx.set_shadow_map_gradation_param(&map, -1e-9), "depth");
    for slot in [3, usize::MAX] {
        assert_invalid(dx.set_use_shadow_map(slot, None), "slot");
        assert_invalid(dx.set_use_shadow_map(slot, Some(&map)), "slot");
        assert_invalid(dx.set_light_use_shadow_map(slot, false), "slot");
        assert_invalid(
            dx.set_light_use_shadow_map_handle(&_light, slot, false),
            "slot",
        );
    }

    // どの設定も変わっていない。
    fill_map(&dx, &map, 0.25);
    assert_eq!(dx.shadow_map_view_projection_matrix(&map).unwrap(), matrix);
    clear(&dx, BACK);
    draw_even(&dx);
    assert_color(screen(&dx).pixel(9, 9), flat_color(0.0), (9, 9));

    // 小さくても、下限より大きい範囲は使える。`f32`のベクトルも渡せる。
    dx.set_shadow_map_draw_area(&map, one, v(1.0 + 1.1e-8, 1.0 + 1.1e-8, 1.0 + 1.1e-8))
        .unwrap();
    dx.shadow_map_draw(&map, || Ok(())).unwrap();
    dx.set_shadow_map_draw_area(&map, Vector::new(0.0, 0.0, 0.0), Vector::new(1.0, 2.0, 3.0))
        .unwrap();
    dx.shadow_map_draw(&map, || Ok(())).unwrap();
    // 大きすぎて行列を求められない範囲では、描画を始めない。
    let matrix = dx.shadow_map_view_projection_matrix(&map).unwrap();
    let huge = v(1.5e308, 1.5e308, 1.5e308);
    dx.set_shadow_map_draw_area(&map, -huge, huge).unwrap();
    let never = || panic!("呼ばれないはずの関数");
    assert_invalid(dx.shadow_map_draw(&map, never), "shadow_map");
    assert_eq!(dx.shadow_map_view_projection_matrix(&map).unwrap(), matrix);
    dx.clear_draw_screen().unwrap();
    dx.end().unwrap();
}

#[test]
fn 映る範囲が決まらないカメラでは記録する範囲を設定する必要がある() {
    let _lock = common::lock();
    let dx = init();
    let map = dx.make_shadow_map(16, 16).unwrap();
    // 逆行列がなく、画面の位置をワールド座標に変換できない射影。
    let mut matrix = dx.transform_to_projection_matrix();
    matrix.m[0] = [0.0; 4];
    dx.set_transform_to_projection(matrix).unwrap();
    assert_invalid(dx.shadow_map_draw(&map, || Ok(())), "shadow_map");
    dx.set_shadow_map_draw_area(&map, AREA.0, AREA.1).unwrap();
    dx.shadow_map_draw(&map, || Ok(())).unwrap();
    dx.end().unwrap();
}

#[test]
fn 別のdxのシャドウマップを拒否する() {
    let _lock = common::lock();
    let dx = init();
    let map = make_map(&dx);
    let light = dx.create_dir_light_handle(DIRECTION).unwrap();
    dx.end().unwrap();
    let dx = init();
    let mismatch = Err(Error::HandleOwnerMismatch);
    let results = [
        dx.set_shadow_map_light_direction(&map, DIRECTION),
        dx.set_shadow_map_draw_area(&map, AREA.0, AREA.1),
        dx.reset_shadow_map_draw_area(&map),
        dx.set_shadow_map_adjust_depth(&map, 0.0),
        dx.set_shadow_map_gradation_param(&map, 0.0),
        dx.set_shadow_map_blur_param(&map, 0),
        dx.shadow_map_draw(&map, || panic!("呼ばれないはずの関数")),
        dx.set_use_shadow_map(0, Some(&map)),
        dx.shadow_map_view_projection_matrix(&map).map(drop),
        dx.test_draw_shadow_map(&map, 0, 0, 1, 1),
        dx.set_light_use_shadow_map_handle(&light, 0, false),
    ];
    for (i, result) in results.into_iter().enumerate() {
        assert_eq!(result, mismatch, "{i}");
    }
    dx.end().unwrap();
}

#[test]
fn 描画を使わない設定ではエラーになる() {
    let _lock = common::lock();
    let dx = builder().not_draw(true).init().unwrap();
    let disabled = Error::Graphics(GraphicsError::Disabled);
    assert_eq!(dx.make_shadow_map(16, 16), Err(disabled.clone()));
    assert_eq!(dx.set_use_shadow_map(0, None), Err(disabled));
    // ライトの設定は変えられる。
    dx.set_light_use_shadow_map(0, false).unwrap();
    // カメラの設定も、変わらずに使える。
    dx.set_camera_near_far(1.0, 2.0).unwrap();
    dx.end().unwrap();
}

#[test]
fn 立体の影は形に沿い立体の面にも影が付く() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_z_buffer_3d(true);
    dx.set_write_z_buffer_3d(true);
    let _light = use_flat_light(&dx);
    let map = make_map(&dx);
    let (center, radius) = (v(-15.2, 18.1, 30.0), 12.0);
    dx.shadow_map_draw(&map, || {
        dx.draw_sphere_3d(center, radius, 48, color(WHITE), true)
    })
    .unwrap();
    dx.set_use_shadow_map(0, Some(&map)).unwrap();
    // 手前の面が画面の全体に映る直方体を、床にする。
    let floor = |diffuse: Rgba| {
        let (corner1, corner2) = (v(-50.0, -40.0, FLOOR_Z), v(50.0, 40.0, 95.0));
        dx.draw_cube_3d(corner1, corner2, color(diffuse), true)
    };
    let image = draw(&dx, || floor(FLOOR_COLOR));
    let mut count = [0; 2];
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let position = ortho(f64::from(x) + 0.5, f64::from(y) + 0.5, FLOOR_Z);
            // 光の向きの直線と、球の中心の距離。
            let distance = (position - center).cross(unit(DIRECTION)).size();
            if (distance - radius).abs() < 1.5 {
                continue;
            }
            let is_shadow = distance < radius;
            count[usize::from(is_shadow)] += 1;
            let rate = f64::from(u8::from(!is_shadow));
            assert_color(image.pixel(x, y), flat_color(rate), (x, y));
        }
    }
    assert!(count.iter().all(|&count| count > 300), "{count:?}");
    dx.end().unwrap();
}

#[test]
fn 影の付いた色にフォグとブレンドを使う() {
    let _lock = common::lock();
    let dx = init();
    let _light = use_flat_light(&dx);
    let map = make_map(&dx);
    dx.shadow_map_draw(&map, || draw_occluder(&dx, ZERO))
        .unwrap();
    dx.set_use_shadow_map(0, Some(&map)).unwrap();
    // 床の奥行きは80なので、フォグの色が4分の1になる。
    dx.set_fog_enable(true);
    dx.set_fog_mode(FogMode::Linear);
    dx.set_fog_start_end(60.0, 140.0).unwrap();
    let fog = [250.0, 40.0, 120.0];
    dx.set_fog_color(250, 40, 120);
    dx.set_draw_blend_mode(BlendMode::Alpha, 255);
    let texel = [255, 128, 64, 153];
    let graph = alpha_graph(&dx, 1, &[texel]);
    let (width, height) = (f64::from(WIDTH), f64::from(HEIGHT));
    let corners = [(0.0, 0.0), (width, 0.0), (0.0, height), (width, height)]
        .map(|(x, y)| ortho(x, y, FLOOR_Z));
    let image = draw(&dx, || {
        draw_quad_with(&dx, corners, FLOOR_COLOR, Some(&graph), true)
    });
    // 混ぜる前の色の丸め(0.6×不透明度0.6)、不透明度の丸め(0.6/255×色の差の最大値255)、混ぜた後の丸め(0.6)の合計。
    let tolerance = 0.6 * 0.6 + 0.6 + 0.6;
    assert_shadow(&image, DIRECTION, tolerance, |rate| {
        [0, 1, 2].map(|i| {
            let surface = f64::from(FLOOR_COLOR[i]) * rate * f64::from(texel[i]) / 255.0;
            let fogged = surface * 0.75 + fog[i] * 0.25;
            fogged * 0.6 + f64::from(BACK[i]) * 0.4
        })
    });
    dx.end().unwrap();
}

#[test]
fn 失敗しても描いたものはぼかさずに残る() {
    let _lock = common::lock();
    let dx = init();
    let map = make_map(&dx);
    dx.set_shadow_map_blur_param(&map, 1000).unwrap();
    let quad = tilted_quad();
    let error = Error::Graphics(GraphicsError::OutputNotFound);
    let result = dx.shadow_map_draw(&map, || {
        draw_quad(&dx, quad)?;
        Err(error.clone())
    });
    assert_eq!(result, Err(error));
    assert_depths(&dx, &map, plane_depth(LightView::standard(), quad));
    dx.end().unwrap();
}

#[test]
fn 描いている間に変えた設定は次に描くときから使う() {
    let _lock = common::lock();
    let dx = init();
    let map = make_map(&dx);
    let quad = tilted_quad();
    dx.shadow_map_draw(&map, || draw_quad(&dx, quad)).unwrap();
    let before = dx.shadow_map_view_projection_matrix(&map).unwrap();
    let area = (v(-30.0, -40.0, 0.0), v(50.0, 40.0, 90.0));
    dx.shadow_map_draw(&map, || {
        dx.set_shadow_map_blur_param(&map, 1000)?;
        dx.set_shadow_map_light_direction(&map, v(0.1, 0.2, 1.0))?;
        dx.set_shadow_map_draw_area(&map, area.0, area.1)?;
        draw_quad(&dx, quad)
    })
    .unwrap();
    assert_depths(&dx, &map, plane_depth(LightView::standard(), quad));
    let after = dx.shadow_map_view_projection_matrix(&map).unwrap();
    assert_eq!(after, before);

    // ぼかしの設定も使われたことを、戻す前に確かめる。
    let view = LightView::new(v(0.1, 0.2, 1.0), &corners(area));
    let draw = || {
        dx.shadow_map_draw(&map, || draw_quad(&dx, quad)).unwrap();
        read_back_shadow_map(&dx, &map).unwrap()
    };
    let blurred = draw();
    dx.set_shadow_map_blur_param(&map, 0).unwrap();
    assert_ne!(draw(), blurred);
    assert_depths(&dx, &map, plane_depth(view, quad));
    dx.end().unwrap();
}

#[test]
fn シャドウマップの隣の画素の間は線形に補間する() {
    let _lock = common::lock();
    let dx = init();
    let _light = use_flat_light(&dx);
    // 画像の描画の設定は使わない。
    dx.set_draw_mode(DrawMode::Nearest);
    let view = LightView::standard();
    let map = dx.make_shadow_map(4, 1).unwrap();
    dx.set_shadow_map_light_direction(&map, DIRECTION).unwrap();
    dx.set_shadow_map_draw_area(&map, AREA.0, AREA.1).unwrap();
    // 左の2画素を0.25、右の2画素を0.5にする。
    dx.shadow_map_draw(&map, || {
        draw_quad(&dx, view.facing_quad((0.0, 0.0), 1.5, 0.5))?;
        draw_quad(&dx, view.facing_quad((-1.5, 0.0), 1.5, 0.25))
    })
    .unwrap();
    dx.set_shadow_map_adjust_depth(&map, 0.0).unwrap();
    dx.set_shadow_map_gradation_param(&map, 0.25).unwrap();
    dx.set_use_shadow_map(0, Some(&map)).unwrap();
    clear(&dx, BACK);
    draw_even(&dx);
    let image = screen(&dx);
    // 補間の重みの精度は1/256以上で、明るさは、重みに対して最大で1.5倍の傾きで変わる。
    let tolerance = COLOR_TOLERANCE + 200.0 * 1.5 / 256.0;
    let mut middle = 0;
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let base = ortho(f64::from(x) + 0.5, f64::from(y) + 0.5, 0.0);
            let z = (0.5 - view.project(base)[2]) * view.size[2] / view.axes[2].z;
            let px = view.project(base + v(0.0, 0.0, z))[0];
            // 2番目と3番目の画素の中心は、-0.25と0.25になる。
            let weight = ((px + 0.25) / 0.5).clamp(0.0, 1.0);
            let rate = rate(0.25 + 0.25 * weight, 0.5, 0.0, 0.25);
            middle += u32::from(weight > 0.1 && weight < 0.9);
            assert_color_within(image.pixel(x, y), flat_color(rate), (x, y), tolerance);
        }
    }
    assert!(middle > 100, "{middle}");
    dx.end().unwrap();
}

#[test]
fn 画像に描いているときは画像に映る範囲を使う() {
    let _lock = common::lock();
    let dx = init();
    let graph = dx.make_screen(200, 100, false).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    set_ortho_camera(&dx);
    let map = dx.make_shadow_map(16, 16).unwrap();
    dx.set_shadow_map_light_direction(&map, DIRECTION).unwrap();
    dx.shadow_map_draw(&map, || Ok(())).unwrap();
    let matrix = dx.shadow_map_view_projection_matrix(&map).unwrap().unwrap();
    // 高さは48、幅は96。左右と上下に半分ずつ、手前にクリップ面の間の距離だけ広がる。
    let view = LightView::new(
        DIRECTION,
        &corners((v(-96.0, -48.0, -100.0), v(96.0, 48.0, 100.0))),
    );
    for point in [
        v(-96.0, -48.0, -100.0),
        v(96.0, 48.0, 100.0),
        v(1.0, 2.0, 3.0),
    ] {
        let actual = point.transform(&matrix);
        let expected = view.project(point);
        for (actual, expected) in [actual.x, actual.y, actual.z].into_iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-6, "{actual} {expected}");
        }
    }
    dx.end().unwrap();
}

#[test]
fn 描いていないシャドウマップはライトの計算の方法を変えない() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_pixel_lighting(false);
    dx.set_use_lighting(true);
    dx.set_light_enable(false);
    // 床の中央の近くだけが明るくなり、頂点ごとの計算では暗くなる光。
    let atten = LightRangeAtten {
        range: 1e6,
        atten0: 0.0,
        atten1: 0.05,
        atten2: 0.0,
    };
    let _light = dx
        .create_point_light_handle(v(0.0, 0.0, 70.0), atten)
        .unwrap();
    let map = make_map(&dx);
    let floor = || draw(&dx, || draw_floor(&dx, ZERO));
    let by_vertex = floor();
    dx.set_use_shadow_map(0, Some(&map)).unwrap();
    assert_eq!(floor(), by_vertex);
    // 描くと、画素ごとの計算になる。
    dx.shadow_map_draw(&map, || Ok(())).unwrap();
    assert!(floor().pixel(32, 24)[0] > by_vertex.pixel(32, 24)[0] + 50);
    dx.end().unwrap();
}

#[test]
fn ほかの描画の設定と組み合わせても深度だけを記録する() {
    let _lock = common::lock();
    let dx = init();
    let map = make_map(&dx);
    let quad = tilted_quad();
    // 2つ目の描画先は設定でき、シャドウマップにも、設定した画像にも影響しない。
    let graph = dx.make_screen(SIZE, SIZE, true).unwrap();
    dx.shadow_map_draw(&map, || {
        dx.set_render_target_to_shader(1, Some((&graph).into()))?;
        draw_quad(&dx, quad)
    })
    .unwrap();
    assert_depths(&dx, &map, plane_depth(LightView::standard(), quad));
    dx.set_render_target_to_shader(1, None).unwrap();
    assert_pixels(&read_back_graph(&dx, &graph, 0).unwrap(), |_, _| [0; 4]);

    // Zバッファに書き込む2D描画も、シャドウマップには使えない。
    dx.shadow_map_draw(&map, || {
        let result = dx.draw_to_z_buffer(WriteZMode::Clear, || {
            draw_quad(&dx, quad)?;
            dx.draw_pixel((1, 1), color(WHITE))
        });
        assert_eq!(
            result,
            Err(Error::Graphics(GraphicsError::ShadowMapDrawing))
        );
        Ok(())
    })
    .unwrap();
    assert_depths(&dx, &map, plane_depth(LightView::standard(), quad));
    dx.end().unwrap();
}

#[test]
fn 記録した範囲から極端に遠いカメラでは影が付かない() {
    let _lock = common::lock();
    let dx = init();
    let _light = use_flat_light(&dx);
    let map = make_map(&dx);
    dx.set_shadow_map_adjust_depth(&map, -3.0).unwrap();
    // 範囲が小さく、カメラが遠いので、カメラから見たシャドウマップの座標は、`f32`で表せない大きさになる。
    dx.set_shadow_map_draw_area(&map, ZERO, v(2e-8, 2e-8, 2e-8))
        .unwrap();
    dx.shadow_map_draw(&map, || Ok(())).unwrap();
    dx.set_use_shadow_map(0, Some(&map)).unwrap();
    // 遠い位置では、座標の間隔が約1e15になる。それより十分に大きいものを描く。
    let (offset, size) = (v(1e31, -1e31, 1e31), 1e18);
    dx.set_transform_to_view(MatrixD::translation(-offset))
        .unwrap();
    dx.setup_camera_ortho(size).unwrap();
    dx.set_camera_near_far(0.0, size).unwrap();
    clear(&dx, BACK);
    let corners = [(-1.0, 1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
        .map(|(x, y)| offset + v(x, y, 0.5) * size);
    draw_quad_with(&dx, corners, FLOOR_COLOR, None, false).unwrap();
    assert_color(screen(&dx).pixel(9, 9), flat_color(1.0), (9, 9));
    dx.end().unwrap();
}

#[test]
fn デバイスを作り直しても使うシャドウマップの設定が残る() {
    let _lock = common::lock();
    let dx = init();
    let _sun = add_sun(&dx, DIRECTION, 1.0);
    let map = make_map(&dx);
    dx.set_use_shadow_map(1, Some(&map)).unwrap();
    let record = || {
        dx.shadow_map_draw(&map, || draw_occluder(&dx, ZERO))
            .unwrap();
        draw(&dx, || draw_floor(&dx, ZERO))
    };
    let lit = draw(&dx, || draw_floor(&dx, ZERO));
    let shadowed = record();
    assert_ne!(shadowed, lit);
    recover(&dx);
    // シャドウマップの内容は消える。
    assert_eq!(draw(&dx, || draw_floor(&dx, ZERO)), lit);
    assert_eq!(record(), shadowed);
}
