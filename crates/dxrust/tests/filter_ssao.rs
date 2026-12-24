//! 物の隅を暗くするフィルター(SSAO)と、機能レベルや引数の異常の試験。
//!
//! 遮蔽の判定は、原典の`SSAO.hlsl`、`SSAO_Blur.hlsl`、`SSAO_Mix.hlsl`の計算式から求める。
//! 調べる64か所の位置は、`docs/differences.md`に書いた式から求める。

#![cfg(windows)]

mod common;

use std::f64::consts::{FRAC_PI_2, FRAC_PI_8, PI};

use common::graph::{Rgba, base_image, color, screen};
use dxrust::{
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorU8,
    CoreError,
    DrawScreen,
    Dx,
    DxBuilder,
    Error,
    Graph,
    GraphFilter,
    GraphOptions,
    MultiSample,
    Rect,
    ScreenOptions,
    Vertex3d,
    ZBufferBitDepth,
    math::{MatrixD, VectorD},
    testing::{fill_z_buffer, read_back_graph, read_back_z_buffer},
};

const WIDTH: i32 = 48;
const HEIGHT: i32 = 36;
const ALL: Rect = Rect::new(0, 0, WIDTH, HEIGHT);
const BACK: Rgba = [9, 80, 7, 60];
/// 実数から8ビットへの変換の、Direct3D 11の仕様の誤差(0.6段階)に、途中の値の誤差を足したもの。
const TOLERANCE: f64 = 0.65;

fn builder() -> DxBuilder {
    common::builder().graph_mode(WIDTH as u32, HEIGHT as u32)
}

fn v(x: f64, y: f64, z: f64) -> VectorD {
    VectorD::new(x, y, z)
}

fn dot(a: VectorD, b: VectorD) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn cross(a: VectorD, b: VectorD) -> VectorD {
    v(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}

fn scale(a: VectorD, scale: f64) -> VectorD {
    v(a.x * scale, a.y * scale, a.z * scale)
}

fn add(a: VectorD, b: VectorD) -> VectorD {
    v(a.x + b.x, a.y + b.y, a.z + b.z)
}

/// 手前と奥のクリップ面が`near`と`far`のカメラ。
#[derive(Debug, Clone, Copy)]
enum Camera {
    /// 縦の視野角が90度の透視投影。
    Perspective { near: f64, far: f64 },
    /// ビュー座標の1が、1画素になる正射影。
    Ortho { near: f64, far: f64 },
    /// 手前と奥のクリップ面が0と100の`Ortho`で、Z軸が手前を向く。
    RightHanded,
    /// `PERSPECTIVE`の、画面の中心を(10, 7)、拡大率を1.5にしたもの。
    Moved,
}

const PERSPECTIVE: Camera = Camera::Perspective {
    near: 2.0,
    far: 50.0,
};
const ORTHO: Camera = Camera::Ortho {
    near: 0.0,
    far: 100.0,
};

impl Camera {
    /// 視点の正面が映る、画面の座標。
    fn center(self) -> (f64, f64) {
        match self {
            Self::Moved => (10.0, 7.0),
            _ => (f64::from(WIDTH) / 2.0, f64::from(HEIGHT) / 2.0),
        }
    }

    /// 透視投影で、X座標やY座標とZ座標の比が1の位置の、画面の中心からの距離。視野角が90度なので、画面の高さの半分になる。
    fn focal(self) -> f64 {
        let scale = if matches!(self, Self::Moved) {
            1.5
        } else {
            1.0
        };
        f64::from(HEIGHT) / 2.0 * scale
    }

    fn set(self, dx: &Dx) {
        dx.set_draw_3d_scale(1.0).unwrap();
        dx.set_camera_position_and_target_up_vec_y(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0))
            .unwrap();
        match self {
            Self::Perspective { near, far } => {
                dx.set_camera_near_far(near, far).unwrap();
                dx.setup_camera_perspective(FRAC_PI_2).unwrap();
            }
            Self::Ortho { near, far } => {
                dx.setup_camera_ortho(f64::from(HEIGHT)).unwrap();
                dx.set_camera_near_far(near, far).unwrap();
            }
            Self::Moved => {
                PERSPECTIVE.set(dx);
                dx.set_camera_screen_center(10.0, 7.0).unwrap();
                dx.set_draw_3d_scale(1.5).unwrap();
            }
            Self::RightHanded => {
                ORTHO.set(dx);
                let mut matrix = dx.transform_to_projection_matrix();
                matrix.m[2] = matrix.m[2].map(|value| -value);
                dx.set_transform_to_projection(matrix).unwrap();
            }
        }
    }

    /// 手前のクリップ面から奥のクリップ面までの、Z座標の差。
    fn range(self) -> f64 {
        match self {
            Self::RightHanded => -100.0,
            Self::Moved => PERSPECTIVE.range(),
            Self::Perspective { near, far } | Self::Ortho { near, far } => far - near,
        }
    }

    /// Zバッファの値(手前が0、奥が1)に当たる、ビュー座標のZ座標。
    fn view_z(self, depth: f64) -> f64 {
        match self {
            // depth = far / (far - near) * (1 - near / z)
            Self::Perspective { near, far } => near * far / (far - depth * (far - near)),
            Self::Ortho { near, far } => near + depth * (far - near),
            Self::RightHanded => -100.0 * depth,
            Self::Moved => PERSPECTIVE.view_z(depth),
        }
    }

    /// 画面の座標`(x, y)`で、ビュー座標のZ座標が`z`の位置。
    fn view(self, x: f64, y: f64, z: f64) -> VectorD {
        let center = self.center();
        let (x, y) = (x - center.0, center.1 - y);
        match self {
            Self::Perspective { .. } | Self::Moved => {
                let scale = z / self.focal();
                v(x * scale, y * scale, z)
            }
            Self::Ortho { .. } | Self::RightHanded => v(x, y, z),
        }
    }

    /// `view`の逆。視点より後ろの位置では`None`。
    fn screen(self, position: VectorD) -> Option<(f64, f64)> {
        let scale = match self {
            Self::Perspective { .. } | Self::Moved if position.z <= 0.0 => return None,
            Self::Perspective { .. } | Self::Moved => self.focal() / position.z,
            Self::Ortho { .. } | Self::RightHanded => 1.0,
        };
        let center = self.center();
        Some((position.x * scale + center.0, center.1 - position.y * scale))
    }
}

/// フィルターの設定。
#[derive(Debug, Clone, Copy)]
struct Setting {
    radius: f64,
    min: f64,
    max: f64,
    strength: f64,
    color: Rgba,
    power: f64,
}

const SETTING: Setting = Setting {
    radius: 6.0,
    min: 0.003,
    max: 0.5,
    strength: 1.0,
    color: [0, 0, 0, 0],
    power: 1.0,
};

impl Setting {
    fn filter(self, color_with_depth: &Graph) -> GraphFilter {
        GraphFilter::Ssao {
            color_with_depth: color_with_depth.clone(),
            kernel_radius: self.radius as f32,
            min_distance: self.min as f32,
            max_distance: self.max as f32,
            strength: self.strength as f32,
            occlusion_color: color(self.color),
            occlusion_power: self.power as f32,
        }
    }
}

/// `Ssao`の入力。
struct Scene {
    camera: Camera,
    /// 画素ごとのZバッファの値。手前が0、奥が1。
    depths: Vec<f64>,
    normals: Vec<Rgba>,
    colors: Vec<Rgba>,
    /// Zバッファと色のうち、使う範囲。
    area: Rect,
}

impl Scene {
    /// `area`の内側の、最も近い画素の位置。
    fn position(&self, x: i32, y: i32) -> VectorD {
        let x = x.clamp(self.area.left, self.area.right - 1);
        let y = y.clamp(self.area.top, self.area.bottom - 1);
        let z = self.camera.view_z(self.depths[(y * WIDTH + x) as usize]);
        self.camera.view(f64::from(x) + 0.5, f64::from(y) + 0.5, z)
    }

    /// 遮られていない割合の、計算の誤差で変わるかもしれない範囲。
    fn bright(&self, x: i32, y: i32, setting: &Setting) -> (f64, f64) {
        let [nx, ny, nz, _] =
            self.normals[(y * WIDTH + x) as usize].map(|value| f64::from(value) / 127.5 - 1.0);
        let normal = v(nx, ny, nz);
        let length = dot(normal, normal).sqrt();
        if length < 0.01 {
            return (1.0, 1.0);
        }
        let normal = scale(normal, 1.0 / length);
        let axis = if normal.x.abs() < 0.7 {
            v(1.0, 0.0, 0.0)
        } else {
            v(0.0, 1.0, 0.0)
        };
        let tangent = cross(axis, normal);
        let tangent = scale(tangent, 1.0 / dot(tangent, tangent).sqrt());
        let binormal = cross(normal, tangent);
        let (tile_x, tile_y) = ((x - self.area.left) % 4, (y - self.area.top) % 4);
        let turn = f64::from(tile_x + tile_y * 4) * FRAC_PI_8;
        let origin = self.position(x, y);
        // 必ず遮られる数と、遮られるかもしれない数。
        let (mut least, mut most) = (0.0, 0.0);
        for i in 0..64 {
            let i = f64::from(i);
            let height = (0.5 + i * 0.569_840_29).fract();
            let angle = (i * 0.754_877_67).fract() * 2.0 * PI + turn;
            let radius = (0.1 + 0.9 * (i / 64.0).powi(2)) * setting.radius;
            let width = (1.0 - height * height).sqrt();
            let offset = add(
                add(
                    scale(tangent, angle.cos() * width),
                    scale(binormal, angle.sin() * width),
                ),
                scale(normal, height),
            );
            let position = add(origin, scale(offset, radius));
            let Some((screen_x, screen_y)) = self.camera.screen(position) else {
                assert!(position.z < -1e-3, "視点の近くの位置は試験に使えない");
                continue;
            };
            let occludes = |screen_x: f64, screen_y: f64| {
                let found = self.position(screen_x.floor() as i32, screen_y.floor() as i32);
                let distance = (position.z - found.z) / self.camera.range();
                // 16ビットのZ値などから求めた位置の、`f32`の計算の誤差。
                let near = |limit: f64| (distance - limit).abs() < 2e-5;
                let hit = distance > setting.min && distance < setting.max;
                (hit, near(setting.min) || near(setting.max))
            };
            let (hit, mut doubt) = occludes(screen_x, screen_y);
            // 画素の境界の近くでは、隣の画素を読むかもしれない。
            let error = 2e-3;
            for (dx, dy) in [
                (-error, -error),
                (error, -error),
                (-error, error),
                (error, error),
            ] {
                let (other, other_doubt) = occludes(screen_x + dx, screen_y + dy);
                doubt |= other != hit || other_doubt;
            }
            least += f64::from(u8::from(hit && !doubt));
            most += f64::from(u8::from(hit || doubt));
        }
        let [a, b] =
            [least, most].map(|count| (1.0 - count * setting.strength / 64.0).clamp(0.0, 1.0));
        (a.min(b), a.max(b))
    }

    /// 書き込む色の、計算の誤差で変わるかもしれない範囲。
    fn expected(&self, setting: &Setting) -> Vec<[(f64, f64); 3]> {
        let area = self.area;
        let brights: Vec<_> = (0..WIDTH * HEIGHT)
            .map(|i| {
                let (x, y) = (i % WIDTH, i / WIDTH);
                if area.contains_point((x, y)) {
                    self.bright(x, y, setting)
                } else {
                    (f64::NAN, f64::NAN)
                }
            })
            .collect();
        (0..WIDTH * HEIGHT)
            .map(|i| {
                let (x, y) = (i % WIDTH, i / WIDTH);
                let (mut low, mut high) = (0.0, 0.0);
                for offset in 0..25 {
                    let x = (x + offset % 5 - 2).clamp(area.left, area.right - 1);
                    let y = (y + offset / 5 - 2).clamp(area.top, area.bottom - 1);
                    let bright = brights[(y * WIDTH + x) as usize];
                    low += bright.0 / 25.0;
                    high += bright.1 / 25.0;
                }
                let graph = self.colors[i as usize];
                [0, 1, 2].map(|k| {
                    let (from, to) = (f64::from(setting.color[k]), f64::from(graph[k]));
                    let [a, b] =
                        [low, high].map(|bright| from + (to - from) * bright.powf(setting.power));
                    (a.min(b), a.max(b))
                })
            })
            .collect()
    }

    /// `actual`の`rect`の画素を、期待値と比べる。`offset`は、期待値の画素から`actual`の画素までの差。
    #[track_caller]
    fn check(
        &self,
        actual: &dyn Fn(i32, i32) -> Rgba,
        rect: Rect,
        offset: (i32, i32),
        setting: &Setting,
        name: &str,
    ) {
        let expected = self.expected(setting);
        let mut exact = 0;
        for y in rect.top..rect.bottom {
            for x in rect.left..rect.right {
                let expected = expected[(y * WIDTH + x) as usize];
                let actual = actual(x + offset.0, y + offset.1);
                for k in 0..3 {
                    let (low, high) = expected[k];
                    assert!(
                        (low - TOLERANCE..=high + TOLERANCE).contains(&f64::from(actual[k])),
                        "{name} ({x}, {y}) {actual:?} {expected:?}"
                    );
                }
                assert_eq!(actual[3], 255, "{name} ({x}, {y})");
                exact += u32::from(expected.iter().all(|(low, high)| high - low < 1.0));
            }
        }
        // 範囲が広い画素ばかりでは、試験にならない。
        assert!(exact * 2 > rect.width() * rect.height(), "{name} {exact}");
    }
}

fn make_graph(dx: &Dx, pixels: &[Rgba]) -> Graph {
    let image = base_image(ColorData::ARGB8, WIDTH as u32, pixels);
    dx.create_graph(&image, &GraphOptions::default()).unwrap()
}

fn pixels(value: impl Fn(i32, i32) -> Rgba) -> Vec<Rgba> {
    (0..WIDTH * HEIGHT)
        .map(|i| value(i % WIDTH, i / WIDTH))
        .collect()
}

fn options(bit_depth: ZBufferBitDepth) -> GraphOptions {
    GraphOptions {
        draw_valid: Some(ScreenOptions {
            alpha_channel: true,
            z_buffer: Some(bit_depth),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Zバッファと色を持つ画像を作り、描画先にする。
fn depth_screen(dx: &Dx, bit_depth: ZBufferBitDepth, colors: &[Rgba]) -> Graph {
    let image = base_image(ColorData::ARGB8, WIDTH as u32, colors);
    let graph = dx.create_graph(&image, &options(bit_depth)).unwrap();
    dx.set_draw_screen(&graph).unwrap();
    graph
}

/// 書き込み先の画像。
fn dest(dx: &Dx) -> Graph {
    make_graph(dx, &pixels(|_, _| BACK))
}

/// 位置ごとに違う色。
fn colored(x: i32, y: i32) -> Rgba {
    [
        (x * 5 + 15) as u8,
        (y * 7 + 3) as u8,
        (x * 2 + y * 3 + 40) as u8,
        (x * 3 + y) as u8,
    ]
}

/// 位置ごとに向きが違う法線。長さも一定ではない。
fn normal(x: i32, y: i32) -> Rgba {
    match (x + y * 3) % 11 {
        0 => [240, 128, 100, 0],
        1 => [128, 250, 128, 9],
        // 長さがほとんどない。
        2 => [128, 127, 128, 0],
        3 => [160, 90, 60, 0],
        n => [(100 + n * 7) as u8, (160 - n * 8) as u8, 5, 255],
    }
}

/// 奥の面と、手前にある3つの箱を置いた場面を、現在の描画先のZバッファに作る。
/// Zバッファの値(手前が0、奥が1)を返す。
fn fill_scene(dx: &Dx, bit_depth: ZBufferBitDepth, camera: Camera) -> Vec<f64> {
    let mut depths = vec![f64::NAN; (WIDTH * HEIGHT) as usize];
    for (rect, z) in [
        (ALL, 20.0),
        (Rect::new(10, 8, 24, 22), 17.5),
        (Rect::new(20, 14, 40, 30), 15.0),
        (Rect::new(0, 30, 7, 36), 12.0),
    ] {
        let camera = match camera {
            Camera::Moved => PERSPECTIVE,
            camera => camera,
        };
        let depth = match camera {
            Camera::Moved => unreachable!(),
            Camera::Perspective { near, far } => far / (far - near) * (1.0 - near / z),
            Camera::Ortho { near, far } => (z - near) / (far - near),
            Camera::RightHanded => z / 100.0,
        };
        fill_z_buffer(dx, rect, depth as f32).unwrap();
        // Zバッファの形式で表せる値にする。
        let depth = match bit_depth {
            ZBufferBitDepth::Bit16 => (depth * 65535.0).round() / 65535.0,
            ZBufferBitDepth::Bit24 => (depth * 16_777_215.0).round() / 16_777_215.0,
            ZBufferBitDepth::Bit32 => depth,
        };
        for (i, value) in (0..).zip(&mut depths) {
            if rect.contains_point((i % WIDTH, i / WIDTH)) {
                *value = depth;
            }
        }
    }
    depths
}

fn read(dx: &Dx, graph: &Graph) -> impl Fn(i32, i32) -> Rgba + use<> {
    let image = read_back_graph(dx, graph, 0).unwrap();
    move |x, y| image.pixel(x as u32, y as u32)
}

#[test]
fn 隅の暗さは遮られた割合になる() {
    let _lock = common::lock();
    for reversed in [false, true] {
        let dx = builder().use_reversed_z(reversed).init().unwrap();
        for bit_depth in [
            ZBufferBitDepth::Bit16,
            ZBufferBitDepth::Bit24,
            ZBufferBitDepth::Bit32,
        ] {
            for camera in [PERSPECTIVE, ORTHO, Camera::Moved] {
                let (colors, normals) = (pixels(colored), pixels(normal));
                let graph = depth_screen(&dx, bit_depth, &colors);
                let depths = fill_scene(&dx, bit_depth, camera);
                let z_buffer = read_back_z_buffer(&dx).unwrap();
                camera.set(&dx);
                let normal_graph = make_graph(&dx, &normals);
                let dest = dest(&dx);
                let setting = Setting {
                    min: 0.01,
                    ..SETTING
                };
                dx.graph_filter_blt(&normal_graph, &dest, &setting.filter(&graph))
                    .unwrap();
                let scene = Scene {
                    camera,
                    depths,
                    normals,
                    colors,
                    area: ALL,
                };
                let name = format!("{reversed} {bit_depth:?} {camera:?}");
                scene.check(&read(&dx, &dest), ALL, (0, 0), &setting, &name);
                // 入力は変わらない。
                let after = read(&dx, &graph);
                for (i, &pixel) in (0..).zip(&scene.colors) {
                    assert_eq!(after(i % WIDTH, i / WIDTH), pixel);
                }
                assert_eq!(read_back_z_buffer(&dx).unwrap(), z_buffer, "{name}");
            }
        }
        dx.end().unwrap();
    }
}

#[test]
fn 引数ごとに暗さが変わる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let (colors, normals) = (pixels(colored), pixels(normal));
    let graph = depth_screen(&dx, ZBufferBitDepth::Bit32, &colors);
    let depths = fill_scene(&dx, ZBufferBitDepth::Bit32, PERSPECTIVE);
    PERSPECTIVE.set(&dx);
    let normal_graph = make_graph(&dx, &normals);
    let scene = Scene {
        camera: PERSPECTIVE,
        depths,
        normals,
        colors,
        area: ALL,
    };
    let mut results = Vec::new();
    for setting in [
        SETTING,
        Setting {
            radius: 2.5,
            ..SETTING
        },
        // 手前の箱と奥の面の差が、範囲に入らなくなる。
        Setting {
            min: 0.06,
            ..SETTING
        },
        Setting {
            max: 0.04,
            ..SETTING
        },
        Setting {
            strength: 0.4,
            ..SETTING
        },
        // 0より小さくなる明るさは、0に収める。
        Setting {
            strength: 30.0,
            ..SETTING
        },
        Setting {
            color: [200, 100, 50, 7],
            ..SETTING
        },
        Setting {
            power: 3.0,
            ..SETTING
        },
        // 視点より後ろの位置も調べる。
        Setting {
            radius: 40.0,
            ..SETTING
        },
    ] {
        let dest = dest(&dx);
        dx.graph_filter_blt(&normal_graph, &dest, &setting.filter(&graph))
            .unwrap();
        let actual = read(&dx, &dest);
        scene.check(&actual, ALL, (0, 0), &setting, &format!("{setting:?}"));
        results.push(pixels(actual));
    }
    // どの引数も、結果を変える。
    for result in &results[1..] {
        assert_ne!(result, &results[0]);
    }
    // 次の設定では、暗くならない。
    for setting in [
        Setting {
            strength: 0.0,
            ..SETTING
        },
        Setting {
            strength: -5.0,
            ..SETTING
        },
        Setting {
            power: 0.0,
            strength: 1000.0,
            ..SETTING
        },
        Setting {
            min: 0.5,
            max: 0.4,
            ..SETTING
        },
    ] {
        let dest = dest(&dx);
        dx.graph_filter_blt(&normal_graph, &dest, &setting.filter(&graph))
            .unwrap();
        let actual = read(&dx, &dest);
        for (i, &[r, g, b, _]) in (0..).zip(&scene.colors) {
            assert_eq!(actual(i % WIDTH, i / WIDTH), [r, g, b, 255], "{setting:?}");
        }
    }
}

#[test]
fn 明るさが0でも指数が0なら元の色になる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let colors = pixels(colored);
    let graph = depth_screen(&dx, ZBufferBitDepth::Bit32, &colors);
    fill_scene(&dx, ZBufferBitDepth::Bit32, PERSPECTIVE);
    PERSPECTIVE.set(&dx);
    let front = make_graph(&dx, &pixels(|_, _| [128, 128, 0, 255]));
    let run = |power| {
        let dest = dest(&dx);
        let setting = Setting {
            strength: 1000.0,
            power,
            ..SETTING
        };
        dx.graph_filter_blt(&front, &dest, &setting.filter(&graph))
            .unwrap();
        pixels(read(&dx, &dest))
    };
    // 明るさが0の画素がある。
    let black = run(1.0)
        .iter()
        .filter(|pixel| **pixel == [0, 0, 0, 255])
        .count();
    assert!(black > 10, "{black}");
    for (actual, [r, g, b, _]) in run(0.0).into_iter().zip(colors) {
        assert_eq!(actual, [r, g, b, 255]);
    }
}

/// 位置`(x, y)`の画素に映る、法線が`normal`で`through`を通る面の上の点を、4隅とする四角形を描く。
fn draw_plane(dx: &Dx, camera: Camera, rect: Rect, through: VectorD, normal: VectorD) {
    let corner = |x: i32, y: i32| {
        let (x, y) = (f64::from(x), f64::from(y));
        let (near, far) = (camera.view(x, y, 1.0), camera.view(x, y, 2.0));
        let direction = add(far, scale(near, -1.0));
        let distance = dot(add(through, scale(near, -1.0)), normal) / dot(direction, normal);
        Vertex3d {
            position: add(near, scale(direction, distance)),
            normal,
            uv: (0.0, 0.0),
            diffuse: ColorU8::new(255, 255, 255, 255),
            specular: ColorU8::new(0, 0, 0, 255),
        }
    };
    let (a, b) = (corner(rect.left, rect.top), corner(rect.right, rect.top));
    let (c, d) = (
        corner(rect.left, rect.bottom),
        corner(rect.right, rect.bottom),
    );
    // 遮蔽の割合だけを確かめるため、面を白いまま描く。
    dx.set_use_lighting(false);
    dx.draw_polygon_3d(&[a, b, c, d, c, b], None, false)
        .unwrap();
}

/// 画面の中央の奥で直角に交わる2つの面の、左から`x`番目の画素で、半球のうち遮られない割合。
///
/// フィルターの標本を使わず、半球の全体を細かく分けて求める。半径は10で、`t`(0から1)に対して`10 * (0.1 + 0.9 * t^2)`とする。
fn corner_bright(x: i32) -> f64 {
    const NUM: i32 = 40;
    let middle = |i: i32| (f64::from(i) + 0.5) / f64::from(NUM);
    // 左右対称なので、左の面で求める。
    let x = x.min(WIDTH - 1 - x);
    let origin = f64::from(x) + 0.5 - f64::from(WIDTH / 2);
    let side = 0.5_f64.sqrt();
    let mut count = 0;
    for i in 0..NUM.pow(3) {
        let radius = 10.0 * (0.1 + 0.9 * middle(i % NUM).powi(2));
        // 法線(1, 0, -1)の向きと、面に沿う(1, 0, 1)の向きの長さ。
        let height = middle(i / NUM % NUM);
        let along = (1.0 - height * height).sqrt() * (middle(i / NUM / NUM) * 2.0 * PI).cos();
        let position = origin + radius * side * (height + along);
        let depth = origin + radius * side * (along - height);
        // 画素の中心での、面の奥行き。
        let surface = -(position.floor() + 0.5).abs();
        count += i32::from(depth - surface > 0.8);
    }
    1.0 - f64::from(count) / f64::from(NUM.pow(3))
}

#[test]
fn 平らな面は暗くならず奥まった隅は暗くなる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    dx.set_use_z_buffer_3d(true);
    dx.set_write_z_buffer_3d(true);
    let encode = |normal: VectorD| {
        let [x, y, z] = [normal.x, normal.y, normal.z]
            .map(|value| ((value + 1.0) * 127.5).round().clamp(0.0, 255.0) as u8);
        [x, y, z, 255]
    };
    // 1画素の中での面の傾きによる奥行きの差は、遮蔽とみなさない。
    let setting = |camera| Setting {
        radius: match camera {
            Camera::Perspective { .. } => 3.0,
            _ => 10.0,
        },
        min: match camera {
            Camera::Perspective { .. } => 0.01,
            _ => 0.008,
        },
        ..SETTING
    };
    // 画面の外の位置では、端の画素と比べるため、半径とぼかしの分だけ離れた画素を確かめる。
    const MARGIN: i32 = 12;
    let run = |camera: Camera, planes: &[(Rect, VectorD, VectorD)]| {
        let graph = depth_screen(&dx, ZBufferBitDepth::Bit32, &pixels(|_, _| [0; 4]));
        dx.clear_draw_screen().unwrap();
        camera.set(&dx);
        let mut normals = pixels(|_, _| [0; 4]);
        for &(rect, through, normal) in planes {
            draw_plane(&dx, camera, rect, through, normal);
            for (i, pixel) in (0..).zip(&mut normals) {
                if rect.contains_point((i % WIDTH, i / WIDTH)) {
                    *pixel = encode(normal);
                }
            }
        }
        let dest = dest(&dx);
        dx.graph_filter_blt(
            &make_graph(&dx, &normals),
            &dest,
            &setting(camera).filter(&graph),
        )
        .unwrap();
        read(&dx, &dest)
    };
    for camera in [PERSPECTIVE, ORTHO] {
        // 正面を向いた面、左右に傾いた面、床のような面。
        for normal in [
            v(0.0, 0.0, -1.0),
            v(0.3, 0.0, -0.91_f64.sqrt()),
            v(-0.3, 0.0, -0.91_f64.sqrt()),
            v(0.0, 0.3, -0.91_f64.sqrt()),
        ] {
            let actual = run(camera, &[(ALL, v(0.0, 0.0, 10.0), normal)]);
            for y in MARGIN..HEIGHT - MARGIN {
                for x in MARGIN..WIDTH - MARGIN {
                    let [bright, ..] = actual(x, y);
                    assert_eq!(bright, 255, "{camera:?} {normal:?} ({x}, {y}) {bright}");
                }
            }
        }
    }
    // 左右の面が、画面の中央の奥で直角に交わる。
    let side = 0.5_f64.sqrt();
    let (left, right) = (Rect::new(0, 0, 24, HEIGHT), Rect::new(24, 0, WIDTH, HEIGHT));
    let actual = run(
        ORTHO,
        &[
            (left, v(0.0, 0.0, 30.0), v(side, 0.0, -side)),
            (right, v(0.0, 0.0, 30.0), v(-side, 0.0, -side)),
        ],
    );
    for y in MARGIN..HEIGHT - MARGIN {
        let bright = |x: i32| i32::from(actual(x, y)[0]);
        // 描いた面は白く、遮られると黒くなる。
        for x in 21..27 {
            let expected: f64 = (x - 2..=x + 2).map(|x| corner_bright(x) / 5.0).sum();
            // 64か所の標本で求めた割合の誤差として、3%を認める。
            let difference = f64::from(bright(x)) / 255.0 - expected;
            assert!(difference.abs() < 0.03, "({x}, {y}) {difference}");
        }
        // 半径より離れた画素は、暗くならない。
        assert_eq!((bright(10), bright(37)), (255, 255), "{y}");
    }
    // 逆に、手前に出た角は暗くならない。
    let actual = run(
        ORTHO,
        &[
            (left, v(0.0, 0.0, 30.0), v(-side, 0.0, -side)),
            (right, v(0.0, 0.0, 30.0), v(side, 0.0, -side)),
        ],
    );
    for y in MARGIN..HEIGHT - MARGIN {
        for x in MARGIN..WIDTH - MARGIN {
            assert_eq!(actual(x, y)[0], 255, "({x}, {y})");
        }
    }
}

#[test]
fn 範囲と書き込み先を選べる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let (colors, normals) = (pixels(colored), pixels(normal));
    let new_screen = || {
        let graph = depth_screen(&dx, ZBufferBitDepth::Bit32, &colors);
        let depths = fill_scene(&dx, ZBufferBitDepth::Bit32, PERSPECTIVE);
        PERSPECTIVE.set(&dx);
        (graph, depths)
    };
    let (graph, depths) = new_screen();
    let normal_graph = make_graph(&dx, &normals);
    let mut scene = Scene {
        camera: PERSPECTIVE,
        depths,
        normals: normals.clone(),
        colors: colors.clone(),
        area: ALL,
    };
    let filter = SETTING.filter(&graph);

    // 範囲の結果は、全体の結果の一部と同じになる。
    let rect = Rect::new(13, 9, 38, 27);
    let small = dest(&dx);
    dx.graph_filter_rect_blt(&normal_graph, rect, &small, 2, 5, &filter)
        .unwrap();
    let actual = read(&dx, &small);
    scene.check(&actual, rect, (2 - 13, 5 - 9), &SETTING, "範囲");
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            if !Rect::new(2, 5, 2 + 25, 5 + 18).contains_point((x, y)) {
                assert_eq!(actual(x, y), BACK, "({x}, {y})");
            }
        }
    }

    // 法線の画像、色の画像、裏画面に書き込む。
    let same = make_graph(&dx, &normals);
    dx.graph_filter(&same, &filter).unwrap();
    scene.check(&read(&dx, &same), ALL, (0, 0), &SETTING, "法線の画像");
    dx.graph_filter_blt(&normal_graph, DrawScreen::Back, &filter)
        .unwrap();
    let image = screen(&dx);
    let back = |x: i32, y: i32| {
        let [r, g, b, _] = image.pixel(x as u32, y as u32);
        [r, g, b, 255]
    };
    scene.check(&back, ALL, (0, 0), &SETTING, "裏画面");
    dx.graph_filter_blt(&normal_graph, &graph, &filter).unwrap();
    scene.check(&read(&dx, &graph), ALL, (0, 0), &SETTING, "色の画像");

    // 分割した画像では、分割した範囲の外側のZ値と法線を使わない。
    let (graph, _) = new_screen();
    let area = Rect::new(9, 5, 40, 32);
    let part = dx.derivation_graph(&graph, area).unwrap();
    let shifted = make_graph(
        &dx,
        &pixels(|x, y| {
            let (x, y) = (x + 9 - 3, y + 5 - 2);
            if area.contains_point((x, y)) {
                normal(x, y)
            } else {
                [255, 0, 255, 0]
            }
        }),
    );
    let normal_part = dx
        .derivation_graph(&shifted, Rect::new(3, 2, 3 + 31, 2 + 27))
        .unwrap();
    let dest = dest(&dx);
    dx.graph_filter_blt(&normal_part, &dest, &SETTING.filter(&part))
        .unwrap();
    scene.area = area;
    scene.check(&read(&dx, &dest), area, (-9, -5), &SETTING, "分割した画像");
}

#[test]
fn 描画先を変えた後でもカメラを設定し直せば使える() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let (colors, normals) = (pixels(colored), pixels(normal));
    let graph = depth_screen(&dx, ZBufferBitDepth::Bit32, &colors);
    let depths = fill_scene(&dx, ZBufferBitDepth::Bit32, PERSPECTIVE);
    let scene = Scene {
        camera: PERSPECTIVE,
        depths,
        normals: normals.clone(),
        colors,
        area: ALL,
    };
    let normal_graph = make_graph(&dx, &normals);
    // 描画先が、画像の2倍の大きさでも、同じ範囲が映るカメラならよい。
    let large = dx
        .make_screen(WIDTH as u32 * 2, HEIGHT as u32 * 2, true)
        .unwrap();
    dx.set_draw_screen(&large).unwrap();
    PERSPECTIVE.set(&dx);
    let dest = dest(&dx);
    dx.graph_filter_blt(&normal_graph, &dest, &SETTING.filter(&graph))
        .unwrap();
    scene.check(&read(&dx, &dest), ALL, (0, 0), &SETTING, "大きい描画先");
}

#[test]
fn カメラを残して描画先を変えても使える() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    dx.set_use_set_draw_screen_setting_reset(false);
    let (colors, normals) = (pixels(colored), pixels(normal));
    let graph = depth_screen(&dx, ZBufferBitDepth::Bit32, &colors);
    let depths = fill_scene(&dx, ZBufferBitDepth::Bit32, PERSPECTIVE);
    PERSPECTIVE.set(&dx);
    // カメラを設定したときの描画先を基準にするので、縦横比が違う描画先に変えてもよい。
    let large = dx
        .make_screen(WIDTH as u32 * 2, HEIGHT as u32 * 3, true)
        .unwrap();
    dx.set_draw_screen(&large).unwrap();
    let scene = Scene {
        camera: PERSPECTIVE,
        depths,
        normals: normals.clone(),
        colors,
        area: ALL,
    };
    let dest = dest(&dx);
    let normal_graph = make_graph(&dx, &normals);
    let check = |name: &str| {
        dx.graph_filter_blt(&normal_graph, &dest, &SETTING.filter(&graph))
            .unwrap();
        scene.check(&read(&dx, &dest), ALL, (0, 0), &SETTING, name);
    };
    check("残したカメラ");

    // 画面の中心かビューポート行列を設定すると、今の描画先が基準になる。
    let (width, height) = (f64::from(WIDTH) * 2.0, f64::from(HEIGHT) * 3.0);
    let (x, y) = (width / 2.0, height / 2.0);
    dx.set_camera_screen_center(x, y).unwrap();
    check("画面の中心");

    dx.set_draw_screen(&graph).unwrap();
    PERSPECTIVE.set(&dx);
    dx.set_draw_screen(&large).unwrap();
    dx.set_transform_to_viewport(MatrixD::viewport(x, y, width, height))
        .unwrap();
    check("ビューポート行列");
}

#[test]
fn カメラの位置と向きとワールド行列に左右されない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let (colors, normals) = (pixels(colored), pixels(normal));
    let run = |moved: bool| {
        let graph = depth_screen(&dx, ZBufferBitDepth::Bit32, &colors);
        fill_scene(&dx, ZBufferBitDepth::Bit32, PERSPECTIVE);
        PERSPECTIVE.set(&dx);
        if moved {
            dx.set_camera_position_and_target_up_vec_y(v(30.0, 40.0, -50.0), v(-10.0, 5.0, 20.0))
                .unwrap();
            // 平行移動だけでは、誤って使っても打ち消し合うので、X軸の周りの回転も加える。
            let world = MatrixD::new([
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, -1.0, 0.0, 0.0],
                [5.0, -3.0, 7.0, 1.0],
            ]);
            dx.set_transform_to_world(world).unwrap();
        }
        let dest = dest(&dx);
        let source = make_graph(&dx, &normals);
        dx.graph_filter_blt(&source, &dest, &SETTING.filter(&graph))
            .unwrap();
        pixels(read(&dx, &dest))
    };
    // 法線と位置はビュー座標で扱うので、Zバッファと射影が同じなら、結果も同じになる。
    let expected = run(false);
    assert_ne!(expected, colors, "遮られる画素がある");
    assert_eq!(run(true), expected);
}

#[test]
fn 右手座標系のカメラでも使える() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let (colors, normals) = (
        pixels(colored),
        pixels(|x, y| {
            // 面の手前がZ軸の正の向きになる。
            let [r, g, b, a] = normal(x, y);
            [r, g, 255 - b, a]
        }),
    );
    let graph = depth_screen(&dx, ZBufferBitDepth::Bit32, &colors);
    let depths = fill_scene(&dx, ZBufferBitDepth::Bit32, Camera::RightHanded);
    Camera::RightHanded.set(&dx);
    let normal_graph = make_graph(&dx, &normals);
    let dest = dest(&dx);
    dx.graph_filter_blt(&normal_graph, &dest, &SETTING.filter(&graph))
        .unwrap();
    let scene = Scene {
        camera: Camera::RightHanded,
        depths,
        normals,
        colors,
        area: ALL,
    };
    scene.check(&read(&dx, &dest), ALL, (0, 0), &SETTING, "右手座標系");
}

/// `name`の引数が不正なエラーか。
#[track_caller]
fn assert_invalid(result: Result<(), Error>, expected: &str) {
    let Err(Error::Core(CoreError::InvalidArgument { name, .. })) = &result else {
        panic!("{result:?}");
    };
    assert_eq!(*name, expected);
}

#[test]
fn 不正な引数を拒否する() {
    let _lock = common::lock();
    let old = builder().init().unwrap();
    let foreign = old.make_screen(4, 4, true).unwrap();
    old.end().unwrap();

    let dx = builder().init().unwrap();
    let white = pixels(|_, _| [255; 4]);
    let graph = depth_screen(&dx, ZBufferBitDepth::Bit16, &white);
    PERSPECTIVE.set(&dx);
    let source = make_graph(&dx, &pixels(normal));
    let dest = dest(&dx);
    // 書き込む部分がなくても、引数を確かめる。
    let run = |filter: &GraphFilter| {
        let result = dx.graph_filter_blt(&source, &dest, filter);
        assert_eq!(
            dx.graph_filter_rect_blt(&source, ALL, &dest, 1000, 0, filter),
            result
        );
        result
    };
    for (width, height) in [(0, 1), (1, 0), (0, 0)] {
        assert_invalid(run(&GraphFilter::BicubicScale { width, height }), "filter");
        assert_invalid(run(&GraphFilter::Lanczos3Scale { width, height }), "filter");
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for setting in [
            Setting {
                radius: value,
                ..SETTING
            },
            Setting {
                min: value,
                ..SETTING
            },
            Setting {
                max: value,
                ..SETTING
            },
            Setting {
                strength: value,
                ..SETTING
            },
            Setting {
                power: value,
                ..SETTING
            },
        ] {
            assert_invalid(run(&setting.filter(&graph)), "filter");
        }
    }
    let negative = Setting {
        power: -0.1,
        ..SETTING
    };
    assert_invalid(run(&negative.filter(&graph)), "filter");

    // 大きさが違う画像、Zバッファのない画像、描画先でない画像、キューブマップ、別の`Dx`の画像。
    for (width, height) in [(WIDTH - 1, HEIGHT), (WIDTH, HEIGHT + 1), (HEIGHT, WIDTH)] {
        let other = dx.make_screen(width as u32, height as u32, true).unwrap();
        assert_invalid(run(&SETTING.filter(&other)), "color_with_depth");
    }
    let without_z = GraphOptions {
        draw_valid: Some(ScreenOptions {
            z_buffer: None,
            ..Default::default()
        }),
        ..Default::default()
    };
    let other = dx
        .make_graph_with_options(WIDTH as u32, HEIGHT as u32, &without_z)
        .unwrap();
    assert_invalid(run(&SETTING.filter(&other)), "color_with_depth");
    assert_invalid(run(&SETTING.filter(&source)), "color_with_depth");
    let cube_options = GraphOptions {
        cube_map: true,
        ..options(ZBufferBitDepth::Bit16)
    };
    let size = 32;
    let cube = dx
        .make_graph_with_options(size, size, &cube_options)
        .unwrap();
    // 大きさは同じにして、キューブマップであることだけを理由にする。
    let square = Rect::new(0, 0, size as i32, size as i32);
    let square = dx.derivation_graph(&source, square).unwrap();
    assert_invalid(
        dx.graph_filter_blt(&square, &dest, &SETTING.filter(&cube)),
        "color_with_depth",
    );
    assert_eq!(
        run(&SETTING.filter(&foreign)),
        Err(Error::HandleOwnerMismatch)
    );

    // 逆行列のない射影、奥のクリップ面が無限に遠い射影、`f32`で表せない射影。
    let projection = dx.transform_to_projection_matrix();
    let mut flat = projection;
    flat.m[0] = [0.0; 4];
    let mut infinite = projection;
    infinite.m[2][2] = 1.0;
    infinite.m[3][2] = -2.0;
    let mut huge = projection;
    huge.m = huge.m.map(|row| row.map(|value| value * 1e60));
    for matrix in [flat, infinite, huge] {
        let matrix: MatrixD = matrix;
        dx.set_transform_to_projection(matrix).unwrap();
        assert_invalid(run(&SETTING.filter(&graph)), "filter");
    }
    dx.set_transform_to_projection(projection).unwrap();

    // どの場合も、書き込み先は変わらない。
    let actual = read(&dx, &dest);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            assert_eq!(actual(x, y), BACK);
        }
    }
    assert_eq!(run(&SETTING.filter(&graph)), Ok(()));
}

#[test]
fn マルチサンプルのzバッファを拒否する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            multi_sample: MultiSample {
                samples: 4,
                quality: 0,
            },
            z_buffer: Some(ZBufferBitDepth::Bit16),
            ..Default::default()
        }),
        ..Default::default()
    };
    let graph = dx
        .make_graph_with_options(WIDTH as u32, HEIGHT as u32, &options)
        .unwrap();
    let source = make_graph(&dx, &pixels(normal));
    assert_invalid(
        dx.graph_filter_blt(&source, dest(&dx), &SETTING.filter(&graph)),
        "color_with_depth",
    );
}

#[test]
fn 小数の法線の画像では極端な値でも失敗しない() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    let graph = depth_screen(&dx, ZBufferBitDepth::Bit16, &pixels(colored));
    fill_scene(&dx, ZBufferBitDepth::Bit16, PERSPECTIVE);
    PERSPECTIVE.set(&dx);
    let format = ChannelFormat::new(4, ChannelType::F16).unwrap();
    let image = base_image(format.into(), WIDTH as u32, &pixels(normal));
    let source = dx.create_graph(&image, &GraphOptions::default()).unwrap();
    for value in [f64::from(f32::MAX), f64::from(f32::MIN), 0.0, 1e-40] {
        for setting in [
            Setting {
                radius: value,
                ..SETTING
            },
            Setting {
                strength: value,
                ..SETTING
            },
            Setting {
                min: value,
                ..SETTING
            },
            Setting {
                max: value,
                ..SETTING
            },
            Setting {
                power: value.max(0.0),
                ..SETTING
            },
        ] {
            let dest = dest(&dx);
            dx.graph_filter_blt(&source, &dest, &setting.filter(&graph))
                .unwrap();
            // 色は、元の色と黒の間になる。
            let actual = read(&dx, &dest);
            for y in 0..HEIGHT {
                for x in 0..WIDTH {
                    let ([r, g, b, a], [r1, g1, b1, _]) = (actual(x, y), colored(x, y));
                    assert!(r <= r1 && g <= g1 && b <= b1 && a == 255, "{setting:?}");
                }
            }
        }
    }
}
