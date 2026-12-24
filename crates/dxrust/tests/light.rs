//! ライトとマテリアルの試験。
//!
//! 期待値は、照明式を`f64`で計算する`Model::shade`から求める。式は、原典のシェーダー
//! `Base_3D_PixelLighting_PS.hlsl`などと、ライトの定義から書いた。

#![cfg(windows)]

mod common;

use common::{
    assert_pixels,
    graph::{Rgba, alpha_graph, clear, color, opaque_graph, screen},
    scene::{FACING, HEIGHT, WIDTH, builder, ortho, set_ortho_camera, set_perspective_camera, v},
};
use dxrust::{
    BillboardStyle,
    BlendMode,
    ColorF,
    ColorU8,
    CoreError,
    CubeData,
    DrawScreen,
    Dx,
    Error,
    Graph,
    HandleType,
    Light,
    LightRangeAtten,
    LightType,
    MaterialParam,
    MatrixD,
    SurfaceColor,
    Vector,
    VectorD,
    Vertex3d,
    testing::{Image, read_back_graph},
};

const BACK: Rgba = [9, 8, 7, 255];
const WHITE: Rgba = [255; 4];
const BLACK: Rgba = [0, 0, 0, 255];
const ZERO: VectorD = VectorD::new(0.0, 0.0, 0.0);

/// 期待値との差の上限。8ビットへの変換の誤差は、Direct3D 11の仕様で0.6以下になる。残りは`f32`の計算の誤差。
const TOLERANCE: f64 = 0.65;

/// 頂点の色。
const DIFFUSE: Rgba = [200, 150, 100, 255];
const SPECULAR: Rgba = [90, 130, 170, 255];

/// 視点の方向の決まり方。
#[derive(Clone, Copy)]
enum Eye {
    /// どの位置からも同じ向き。
    Parallel(VectorD),
    At(VectorD),
}

#[derive(Clone, Copy)]
struct LightSetting {
    kind: LightType,
    diffuse: ColorF,
    specular: ColorF,
    ambient: ColorF,
    direction: VectorD,
    position: VectorD,
    range_atten: LightRangeAtten,
    angles: (f32, f32),
}

/// 照明の計算に使う、すべての値。
#[derive(Clone)]
struct Model {
    eye: Eye,
    lights: Vec<LightSetting>,
    material: MaterialParam,
    global_ambient: ColorF,
    angle_attenuation: bool,
    half_lambert: bool,
    diffuse: [f64; 3],
    specular: [f64; 3],
}

fn rgb(ColorF { r, g, b, .. }: ColorF) -> [f64; 3] {
    [r, g, b].map(f64::from)
}

fn unorm([r, g, b, _]: Rgba) -> [f64; 3] {
    [r, g, b].map(|value| f64::from(value) / 255.0)
}

fn unit(vector: VectorD) -> VectorD {
    vector.normalize().unwrap()
}

/// 点光源を基準にした設定。
fn point_light(position: VectorD, range: f32, attens: [f32; 3]) -> LightSetting {
    let [atten0, atten1, atten2] = attens;
    LightSetting {
        kind: LightType::Point,
        diffuse: ColorF::new(0.9, 0.7, 0.5, 1.0),
        specular: ColorF::new(0.6, 0.8, 1.0, 1.0),
        ambient: ColorF::new(0.1, 0.2, 0.3, 1.0),
        direction: v(0.0, 0.0, 1.0),
        position,
        range_atten: LightRangeAtten {
            range,
            atten0,
            atten1,
            atten2,
        },
        angles: (1.0, 0.5),
    }
}

fn dir_light(direction: VectorD) -> LightSetting {
    LightSetting {
        kind: LightType::Directional,
        direction,
        ..point_light(ZERO, 1.0, [1.0, 0.0, 0.0])
    }
}

impl Model {
    fn new(eye: Eye, lights: impl IntoIterator<Item = LightSetting>) -> Self {
        Self {
            eye,
            lights: lights.into_iter().collect(),
            material: MaterialParam::default(),
            global_ambient: ColorF::new(0.0, 0.0, 0.0, 0.0),
            angle_attenuation: true,
            half_lambert: false,
            diffuse: unorm(DIFFUSE),
            specular: unorm(SPECULAR),
        }
    }

    /// `dx`に設定し、作ったライトを返す。既定のライトは止める。
    #[must_use]
    fn apply(&self, dx: &Dx) -> Vec<Light> {
        dx.set_use_lighting(true);
        dx.set_light_enable(false);
        dx.set_material_param(self.material).unwrap();
        dx.set_global_ambient_light(self.global_ambient).unwrap();
        dx.set_use_light_angle_attenuation(self.angle_attenuation);
        dx.set_use_half_lambert_lighting(self.half_lambert);
        let create = |setting: &LightSetting| {
            let &LightSetting {
                direction,
                position,
                range_atten,
                angles: (out_angle, in_angle),
                ..
            } = setting;
            let light = match setting.kind {
                LightType::Directional => dx.create_dir_light_handle(direction),
                LightType::Point => dx.create_point_light_handle(position, range_atten),
                LightType::Spot => dx.create_spot_light_handle(
                    position,
                    direction,
                    out_angle,
                    in_angle,
                    range_atten,
                ),
            }
            .unwrap();
            dx.set_light_dif_color_handle(&light, setting.diffuse)
                .unwrap();
            dx.set_light_spc_color_handle(&light, setting.specular)
                .unwrap();
            dx.set_light_amb_color_handle(&light, setting.ambient)
                .unwrap();
            light
        };
        self.lights.iter().map(create).collect()
    }

    /// 画像の色に掛ける色と、足す色。`normal`の長さは1。
    fn terms(&self, position: VectorD, normal: VectorD) -> ([f64; 3], [f64; 3]) {
        let to_eye = match self.eye {
            Eye::Parallel(direction) => direction,
            Eye::At(eye) => unit(eye - position),
        };
        let (ambient, emissive, global) = (
            rgb(self.material.ambient),
            rgb(self.material.emissive),
            rgb(self.global_ambient),
        );
        let mut color = [0, 1, 2].map(|i| global[i] * ambient[i] + emissive[i]);
        let mut shine = [0.0; 3];
        for light in &self.lights {
            let (to_light, strength) = match light.kind {
                LightType::Directional => (-unit(light.direction), 1.0),
                LightType::Point | LightType::Spot => {
                    let distance = (light.position - position).size();
                    let to_light = unit(light.position - position);
                    let LightRangeAtten {
                        range,
                        atten0,
                        atten1,
                        atten2,
                    } = light.range_atten;
                    let [range, atten0, atten1, atten2] =
                        [range, atten0, atten1, atten2].map(f64::from);
                    assert!((distance - range).abs() > 1e-4, "境界に近い画素がある");
                    let mut strength = if distance < range {
                        1.0 / (atten0 + atten1 * distance + atten2 * distance * distance)
                    } else {
                        0.0
                    };
                    if light.kind == LightType::Spot {
                        let cos = |angle: f32| (f64::from(angle) / 2.0).cos();
                        let (outer, inner) = (cos(light.angles.0), cos(light.angles.1));
                        let cos = -to_light.dot(unit(light.direction));
                        strength *= if inner - outer > 1e-3 {
                            ((cos - outer) / (inner - outer)).clamp(0.0, 1.0)
                        } else {
                            // `f32`の計算の誤差と、実装が縁をぼかす幅(1e-5)より大きい余裕を取る。
                            assert!((cos - outer).abs() > 5e-5, "境界に近い画素がある");
                            f64::from(u8::from(cos > outer))
                        };
                    }
                    (to_light, strength)
                }
            };
            let cos = normal.dot(to_light);
            let angle = match (self.angle_attenuation, self.half_lambert) {
                (false, _) => 1.0,
                (true, true) => (cos * 0.5 + 0.5).powi(2),
                (true, false) => cos.max(0.0),
            };
            // 光が視点の真裏から来るときは、中間の向きがない。
            let half = (to_light + to_eye).normalize().unwrap_or(ZERO);
            let highlight = normal
                .dot(half)
                .max(0.0)
                .powf(f64::from(self.material.power));
            for i in 0..3 {
                color[i] += (rgb(light.diffuse)[i] * self.diffuse[i] * angle
                    + rgb(light.ambient)[i] * ambient[i])
                    * strength;
                shine[i] += rgb(light.specular)[i] * self.specular[i] * highlight * strength;
            }
        }
        (color, shine)
    }

    /// 画像を使わない面の色。
    fn shade(&self, position: VectorD, normal: VectorD) -> [f64; 3] {
        let (color, shine) = self.terms(position, unit(normal));
        [0, 1, 2].map(|i| color[i] + shine[i])
    }
}

/// `expected`は、1.0を最大とする色。
#[track_caller]
fn assert_near(image: &Image, expected: impl Fn(u32, u32) -> [f64; 3]) {
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let expected = expected(x, y).map(|value| value.clamp(0.0, 1.0) * 255.0);
            assert_color(image.pixel(x, y), expected, (x, y));
        }
    }
}

#[track_caller]
fn assert_color(actual: Rgba, expected: [f64; 3], (x, y): (u32, u32)) {
    for i in 0..3 {
        assert!(
            (f64::from(actual[i]) - expected[i]).abs() <= TOLERANCE,
            "画素({x}, {y}) {actual:?} {expected:?}"
        );
    }
}

/// 最も明るい画素と最も暗い画素の、明るさの差。変化のない入力で試験していないことを確かめる。
fn contrast(image: &Image) -> u32 {
    let sums = image
        .pixels
        .iter()
        .map(|[r, g, b, _]| [r, g, b].into_iter().map(|&value| u32::from(value)).sum());
    let (low, high) = sums.fold((u32::MAX, 0), |(low, high): (u32, u32), sum: u32| {
        (low.min(sum), high.max(sum))
    });
    high - low
}

fn vertex(position: VectorD, normal: VectorD) -> Vertex3d<f64> {
    Vertex3d {
        position,
        normal,
        uv: (0.0, 0.0),
        diffuse: color(DIFFUSE),
        specular: color(SPECULAR),
    }
}

/// 左上、右上、左下、右下の順の、四角形の番号。
const QUAD: [u16; 6] = [0, 1, 2, 3, 2, 1];

#[track_caller]
fn render(dx: &Dx, draw: impl FnOnce() -> Result<(), Error>) -> Image {
    clear(dx, BACK);
    draw().unwrap();
    screen(dx)
}

/// `set_ortho_camera`で、画面の全体を覆う平面。Z座標は、`50 + slope.0 * x + slope.1 * y`になる。
#[derive(Clone, Copy)]
struct Plane {
    slope: (f64, f64),
}

const FLAT: Plane = Plane { slope: (0.0, 0.0) };
const TILTED: Plane = Plane { slope: (0.7, -0.4) };

impl Plane {
    /// 画面の座標`(x, y)`に映る位置。
    fn at(self, x: f64, y: f64) -> VectorD {
        let position = ortho(x, y, 50.0);
        position
            + v(
                0.0,
                0.0,
                position.x * self.slope.0 + position.y * self.slope.1,
            )
    }

    /// カメラの側を向く法線。
    fn normal(self) -> VectorD {
        unit(v(self.slope.0, self.slope.1, -1.0))
    }

    fn corners(self) -> [VectorD; 4] {
        let (width, height) = (f64::from(WIDTH), f64::from(HEIGHT));
        [(0.0, 0.0), (width, 0.0), (0.0, height), (width, height)].map(|(x, y)| self.at(x, y))
    }

    fn draw(self, dx: &Dx, graph: Option<&Graph>, trans: bool) -> Result<(), Error> {
        // 法線の長さは、結果に影響しない。
        let vertices = self
            .corners()
            .map(|corner| vertex(corner, self.normal() * 3.0));
        dx.draw_polygon_indexed_3d(&vertices, &QUAD, graph, trans)
    }

    /// 画素の中心に映る位置。
    fn pixel(self, x: u32, y: u32) -> VectorD {
        self.at(f64::from(x) + 0.5, f64::from(y) + 0.5)
    }

    /// `model`の設定で描いた結果が、照明式の値になることを確かめる。
    #[track_caller]
    fn check(self, dx: &Dx, model: &Model) -> Image {
        let _lights = model.apply(dx);
        let image = render(dx, || self.draw(dx, None, false));
        assert_near(&image, |x, y| model.shade(self.pixel(x, y), self.normal()));
        image
    }
}

fn parallel(lights: impl IntoIterator<Item = LightSetting>) -> Model {
    Model::new(Eye::Parallel(FACING), lights)
}

/// 光沢がない設定。
fn matte(lights: impl IntoIterator<Item = LightSetting>) -> Model {
    let mut model = parallel(lights);
    for light in &mut model.lights {
        light.specular = ColorF::new(0.0, 0.0, 0.0, 0.0);
    }
    model
}

/// 立体の、手前の面だけが見えるようにする。
fn use_z_buffer(dx: &Dx) {
    dx.set_use_z_buffer_3d(true);
    dx.set_write_z_buffer_3d(true);
}

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx
}

#[test]
fn 平行光は面の向きだけで明るさが決まる() {
    let _lock = common::lock();
    let dx = init();
    for plane in [FLAT, TILTED] {
        for direction in [
            v(0.0, 0.0, 5.0),
            v(0.3, -0.4, 0.8),
            v(-2.0, 0.0, 0.5),
            // 裏から当たる光では、拡散反射光がない。
            v(0.2, 0.1, -1.0),
        ] {
            let image = plane.check(&dx, &matte([dir_light(direction)]));
            assert_eq!(contrast(&image), 0);
        }
    }
    // 光が進む向きと、面の向きの関係を、式によらず確かめる。
    let _lights = matte([dir_light(v(0.0, 0.0, 1.0))]).apply(&dx);
    let facing = render(&dx, || FLAT.draw(&dx, None, false)).pixel(0, 0);
    // 200 * 0.9、150 * 0.7、100 * 0.5。
    assert_color(facing, [180.0, 105.0, 50.0], (0, 0));
    dx.end().unwrap();
}

#[test]
fn 点光は距離で弱まり範囲の外に届かない() {
    let _lock = common::lock();
    let dx = init();
    let position = v(-6.3, 4.2, 38.1);
    for attens in [
        [1.0, 0.0, 0.0],
        [0.0, 0.05, 0.0],
        [0.0, 0.0, 0.004],
        [0.7, 0.02, 0.0005],
    ] {
        for (plane, range) in [(FLAT, 1000.0), (FLAT, 22.0), (TILTED, 30.0)] {
            let image = plane.check(&dx, &matte([point_light(position, range, attens)]));
            assert!(contrast(&image) > 100, "{attens:?} {range}");
        }
    }
    // 範囲が0の光は、どこにも届かない。
    let image = FLAT.check(&dx, &matte([point_light(position, 0.0, [1.0, 0.0, 0.0])]));
    assert_eq!(contrast(&image), 0);
    dx.end().unwrap();
}

#[test]
fn スポットライトは円錐の内側だけを照らす() {
    let _lock = common::lock();
    let dx = init();
    let light = LightSetting {
        kind: LightType::Spot,
        direction: v(0.3, -0.2, 2.0),
        ..point_light(v(-6.3, 4.2, 28.1), 200.0, [0.8, 0.005, 0.0])
    };
    for angles in [
        (1.4, 0.6),
        (1.0, 0.0),
        (1.21, 1.21),
        (6.0, 1.0),
        (3.02, 3.02),
    ] {
        for plane in [FLAT, TILTED] {
            let model = matte([LightSetting { angles, ..light }]);
            let image = plane.check(&dx, &model);
            assert!(contrast(&image) > 60, "{angles:?}");
        }
    }
    // 角度が0の光は、どこも照らさない。
    let angles = (0.0, 0.0);
    let image = FLAT.check(&dx, &matte([LightSetting { angles, ..light }]));
    assert_eq!(contrast(&image), 0);
    // 角度が2πの光は、点光源と同じになる。
    let angles = (std::f32::consts::TAU, std::f32::consts::TAU);
    let model = matte([LightSetting { angles, ..light }]);
    let image = FLAT.check(&dx, &model);
    let kind = LightType::Point;
    assert_eq!(
        FLAT.check(&dx, &matte([LightSetting { kind, ..light }])),
        image
    );
    dx.end().unwrap();
}

#[test]
fn 環境光と自己発光を足す() {
    let _lock = common::lock();
    let dx = init();
    let mut model = matte([
        dir_light(v(0.5, 0.0, 0.8)),
        point_light(v(3.1, 0.0, 30.0), 28.0, [1.0, 0.03, 0.0]),
    ]);
    model.material.ambient = ColorF::new(0.5, 0.4, 0.9, 1.0);
    TILTED.check(&dx, &model);
    model.global_ambient = ColorF::new(0.2, 0.5, 0.1, 1.0);
    TILTED.check(&dx, &model);
    model.material.emissive = ColorF::new(0.05, 0.1, 0.15, 1.0);
    TILTED.check(&dx, &model);
    // 有効なライトがなくても、ライトによらない光は残る。
    model.lights.clear();
    let image = FLAT.check(&dx, &model);
    // 0.2 * 0.5 + 0.05、0.5 * 0.4 + 0.1、0.1 * 0.9 + 0.15。
    assert_color(image.pixel(0, 0), [38.25, 76.5, 61.2], (0, 0));
    dx.end().unwrap();
}

#[test]
fn 鏡面反射光は視点と光の中間の向きで決まる() {
    let _lock = common::lock();
    let dx = init();
    let point = point_light(v(5.2, -3.1, 41.0), 300.0, [1.0, 0.01, 0.0]);
    for power in [0.0, 0.5, 4.0, 20.0, 300.0] {
        for (plane, light) in [
            (FLAT, point),
            (TILTED, point),
            (TILTED, dir_light(v(0.9, -0.3, 0.6))),
            (
                TILTED,
                LightSetting {
                    kind: LightType::Spot,
                    direction: v(0.0, 0.0, 1.0),
                    angles: (2.0, 0.5),
                    ..point
                },
            ),
        ] {
            let mut model = parallel([light]);
            model.material.power = power;
            plane.check(&dx, &model);
        }
    }
    // 光沢を止めると、拡散反射光だけになる。
    let model = parallel([point]);
    dx.set_use_specular(false);
    let without_specular = matte([point]);
    let _lights = model.apply(&dx);
    for use_vertex_color in [true, false] {
        dx.set_material_use_vert_spc_color(use_vertex_color);
        let image = render(&dx, || FLAT.draw(&dx, None, false));
        assert_near(&image, |x, y| {
            without_specular.shade(FLAT.pixel(x, y), FACING)
        });
    }
    dx.end().unwrap();
}

#[test]
fn 遠近のあるカメラでは視点の位置から光沢を計算する() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    set_perspective_camera(&dx, 1.0, 1000.0);
    // `set_perspective_camera`の座標の式を逆にした、z = 40の面の位置。
    let at = |x: f64, y: f64| v((x - 32.0) / 24.0 * 40.0, (24.0 - y) / 24.0 * 40.0, 40.0);
    let corners = [at(0.0, 0.0), at(64.0, 0.0), at(0.0, 48.0), at(64.0, 48.0)];
    // カメラを動かして回しても、ワールド座標での式の値になる。
    let turn = MatrixD::rotation_y(0.8)
        * MatrixD::rotation_x(-0.3)
        * MatrixD::translation(v(100.0, -50.0, 7.0));
    for (eye, matrix) in [(ZERO, MatrixD::IDENTITY), (ZERO.transform(&turn), turn)] {
        let up = v(0.0, 1.0, 0.0).transform_sr(&matrix);
        let target = v(0.0, 0.0, 1.0).transform(&matrix);
        dx.set_camera_position_and_target_and_up_vec(eye, target, up)
            .unwrap();
        for light in [
            point_light(
                v(7.0, 9.0, 25.0).transform(&matrix),
                300.0,
                [1.0, 0.01, 0.0],
            ),
            dir_light(v(-0.5, -0.3, 1.0).transform_sr(&matrix)),
        ] {
            let model = Model::new(Eye::At(eye), [light]);
            let _lights = model.apply(&dx);
            let normal = v(0.2, 0.1, -1.0).transform_sr(&matrix);
            let vertices = corners.map(|corner| vertex(corner.transform(&matrix), normal));
            let image = render(&dx, || {
                dx.draw_polygon_indexed_3d(&vertices, &QUAD, None, false)
            });
            assert_near(&image, |x, y| {
                let position = at(f64::from(x) + 0.5, f64::from(y) + 0.5);
                model.shade(position.transform(&matrix), normal)
            });
            assert!(contrast(&image) > 50);
        }
    }
    dx.end().unwrap();
}

#[test]
fn ハーフランバートと角度による減衰の設定() {
    let _lock = common::lock();
    let dx = init();
    let lights = [
        dir_light(v(0.9, 0.1, 0.1)),
        point_light(v(-20.0, 3.0, 52.0), 45.0, [1.5, 0.02, 0.0]),
    ];
    for (angle_attenuation, half_lambert) in [(true, true), (false, false), (false, true)] {
        for plane in [FLAT, TILTED] {
            let model = Model {
                angle_attenuation,
                half_lambert,
                ..parallel(lights)
            };
            plane.check(&dx, &model);
        }
    }
    // 真裏からの光では、ハーフランバートでも0になる。
    let mut model = matte([dir_light(v(0.0, 0.0, -1.0))]);
    model.half_lambert = true;
    let image = FLAT.check(&dx, &model);
    assert_eq!(image.pixel(0, 0), BLACK);
    dx.end().unwrap();
}

#[test]
fn 平行光とスポットライトと点光の順に6つまで計算する() {
    let _lock = common::lock();
    let dx = init();
    let gray = |level: f32| ColorF::new(level, level, level, 1.0);
    let light = |kind, level: f32| LightSetting {
        kind,
        diffuse: gray(level),
        direction: v(0.0, 0.0, 1.0),
        angles: (3.0, 2.9),
        ..point_light(v(0.0, 0.0, -40.0), 1000.0, [1.0, 0.0, 0.0])
    };
    // 作る順は、計算する順と変える。どの組み合わせの和も、違う明るさになる。
    let lights = [
        light(LightType::Point, 0.01),
        light(LightType::Spot, 0.02),
        light(LightType::Point, 0.04),
        light(LightType::Directional, 0.08),
        light(LightType::Spot, 0.12),
        light(LightType::Point, 0.16),
        light(LightType::Directional, 0.2),
        light(LightType::Point, 0.3),
    ];
    let order = [3, 6, 1, 4, 0, 2, 5, 7];
    let handles = matte(lights).apply(&dx);
    let used = matte(order[..6].iter().map(|&i| lights[i]));
    let image = render(&dx, || FLAT.draw(&dx, None, false));
    assert_near(&image, |x, y| used.shade(FLAT.pixel(x, y), FACING));

    let expected: Vec<_> = order.iter().map(|&i| handles[i].clone()).collect();
    assert_eq!(dx.enabled_light_handles(), expected);
    // 使うライトを止めると、次のライトを使う。
    dx.set_light_enable_handle(&handles[6], false).unwrap();
    let used = matte([3, 1, 4, 0, 2, 5].map(|i| lights[i]));
    let image = render(&dx, || FLAT.draw(&dx, None, false));
    assert_near(&image, |x, y| used.shade(FLAT.pixel(x, y), FACING));
    // 既定のライトも、作った順では最初の平行光になる。
    dx.set_light_enable(true);
    let enabled = dx.enabled_light_handles();
    assert_eq!(enabled.len(), 8);
    assert!(!handles.contains(&enabled[0]));
    assert_eq!(enabled[1], handles[3]);
    // 破棄したライトは、照らさない。
    drop((handles, expected, enabled));
    assert_eq!(dx.enabled_light_handles().len(), 1);
    dx.set_light_enable(false);
    let image = render(&dx, || FLAT.draw(&dx, None, false));
    assert_pixels(&image, |_, _| BLACK);
    dx.end().unwrap();
}

#[test]
fn 頂点ごとの計算では頂点の色を補間する() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_pixel_lighting(false);
    let spot = LightSetting {
        kind: LightType::Spot,
        direction: v(0.1, 0.0, 1.0),
        angles: (2.2, 0.4),
        ..point_light(v(4.0, 2.0, 12.0), 200.0, [0.5, 0.01, 0.0])
    };
    let mut model = parallel([
        spot,
        dir_light(v(0.4, -0.5, 0.9)),
        point_light(v(-12.0, 9.0, 20.0), 70.0, [1.0, 0.03, 0.001]),
        dir_light(v(-0.4, -0.1, 0.3)),
        dir_light(v(-0.1, 0.7, 0.3)),
        point_light(v(12.0, -9.0, 20.0), 90.0, [2.0, 0.03, 0.001]),
    ]);
    for light in &mut model.lights {
        let half = |value: ColorF| ColorF::new(value.r * 0.3, value.g * 0.3, value.b * 0.3, 1.0);
        light.diffuse = half(light.diffuse);
        light.specular = half(light.specular);
    }
    model.material.ambient = ColorF::new(0.1, 0.2, 0.3, 0.0);
    model.material.emissive = ColorF::new(0.03, 0.02, 0.01, 0.0);
    model.material.power = 5.0;
    for (angle_attenuation, half_lambert) in [(true, false), (true, true), (false, false)] {
        model.angle_attenuation = angle_attenuation;
        model.half_lambert = half_lambert;
        let _lights = model.apply(&dx);
        let image = render(&dx, || TILTED.draw(&dx, None, false));
        let colors = TILTED
            .corners()
            .map(|corner| model.shade(corner, TILTED.normal()));
        let [left_top, right_top, left_bottom, right_bottom] = colors;
        assert_near(&image, |x, y| {
            let (u, v) = (
                (f64::from(x) + 0.5) / f64::from(WIDTH),
                (f64::from(y) + 0.5) / f64::from(HEIGHT),
            );
            // 右上と左下を結ぶ辺で分けた2つの三角形。
            [0, 1, 2].map(|i| {
                if u + v < 1.0 {
                    left_top[i] * (1.0 - u - v) + right_top[i] * u + left_bottom[i] * v
                } else {
                    right_bottom[i] * (u + v - 1.0)
                        + left_bottom[i] * (1.0 - u)
                        + right_top[i] * (1.0 - v)
                }
            })
        });
        assert!(contrast(&image) > 20);
    }
    // 画素ごとの計算では、違う結果になる。
    let vertex_image = render(&dx, || TILTED.draw(&dx, None, false));
    dx.set_use_pixel_lighting(true);
    let pixel_image = TILTED.check(&dx, &model);
    assert_ne!(pixel_image, vertex_image);
    dx.end().unwrap();
}

#[test]
fn 画像の色は拡散反射光だけに掛かる() {
    let _lock = common::lock();
    let dx = init();
    let texel = [100, 200, 50, 255];
    let graph = opaque_graph(&dx, 1, &[texel]);
    let model = parallel([point_light(v(5.2, -3.1, 41.0), 300.0, [1.0, 0.01, 0.0])]);
    let _lights = model.apply(&dx);
    let expected = |add: [f64; 3]| {
        let model = &model;
        move |x: u32, y: u32| {
            let (color, shine) = model.terms(TILTED.pixel(x, y), TILTED.normal());
            [0, 1, 2].map(|i| color[i] * unorm(texel)[i] + shine[i] + add[i])
        }
    };
    for use_pixel_lighting in [true, false] {
        dx.set_use_pixel_lighting(use_pixel_lighting);
        let image = render(&dx, || TILTED.draw(&dx, Some(&graph), false));
        if use_pixel_lighting {
            assert_near(&image, expected([0.0; 3]));
        } else {
            // 頂点の上では、同じ色になる。
            let (color, shine) = model.terms(TILTED.corners()[0], TILTED.normal());
            let expected = [0, 1, 2].map(|i| (color[i] * unorm(texel)[i] + shine[i]) * 255.0);
            let actual = image.pixel(0, 0);
            // 頂点から画素の中心まで離れている分だけ、差がある。
            assert!((0..3).all(|i| (f64::from(actual[i]) - expected[i]).abs() < 4.0));
        }
    }
    // 足す色は、ライトを計算した後に足す。
    dx.set_use_pixel_lighting(true);
    dx.set_draw_add_color(51, 0, 0);
    let image = render(&dx, || TILTED.draw(&dx, Some(&graph), false));
    assert_near(&image, expected([0.2, 0.0, 0.0]));
    dx.set_draw_add_color(0, 0, 0);
    // 画像の色を使わない設定では、白い画像とみなす。
    dx.set_ignore_draw_graph_color(true);
    let image = render(&dx, || TILTED.draw(&dx, Some(&graph), false));
    assert_near(&image, |x, y| {
        model.shade(TILTED.pixel(x, y), TILTED.normal())
    });
    dx.end().unwrap();
}

#[test]
fn アルファブレンドとフォグはライトの計算の後に掛かる() {
    let _lock = common::lock();
    let dx = init();
    let model = parallel([dir_light(v(0.1, 0.2, 1.0))]);
    let _lights = model.apply(&dx);
    let (light, shine) = model.terms(FLAT.pixel(0, 0), FACING);
    let back = unorm(BACK);
    let texel = [100_u8, 80, 50, 128];
    let alpha = 128.0 / 255.0;
    let opacity = 200.0 / 255.0;

    let graph = alpha_graph(&dx, 1, &[texel]);
    let clear_graph = alpha_graph(&dx, 1, &[[0, 0, 0, 0]]);
    // 出力のアルファを混ぜる前に丸めるGPUの誤差を含む。
    let assert_blended = |actual: Rgba, expected: [f64; 3]| {
        assert!(
            (0..3).all(|i| (f64::from(actual[i]) - expected[i]).abs() < 1.5),
            "{actual:?} {expected:?}"
        );
    };
    // 平行光で平らな面を照らすので、頂点ごとに計算しても同じ色になる。
    for use_pixel_lighting in [true, false] {
        dx.set_use_pixel_lighting(use_pixel_lighting);
        dx.set_fog_enable(false);
        // 普通の画像では、光沢にもアルファが掛かる。
        dx.set_draw_blend_mode(BlendMode::Alpha, 200);
        let image = render(&dx, || FLAT.draw(&dx, Some(&graph), true));
        let expected = [0, 1, 2].map(|i| {
            let color = light[i] * unorm(texel)[i] + shine[i];
            (color * alpha * opacity + back[i] * (1.0 - alpha * opacity)) * 255.0
        });
        assert_blended(image.pixel(10, 10), expected);
        // アルファが掛かった画像では、光沢だけにアルファを掛けて、同じ色にする。
        dx.set_draw_blend_mode(BlendMode::PmaAlpha, 200);
        let image = render(&dx, || FLAT.draw(&dx, Some(&graph), true));
        let expected = [0, 1, 2].map(|i| {
            let color = light[i] * unorm(texel)[i] + shine[i] * alpha;
            (color * opacity + back[i] * (1.0 - alpha * opacity)) * 255.0
        });
        assert_blended(image.pixel(10, 10), expected);
        // 透過を使わなければ、光沢にもアルファを掛けない。
        let image = render(&dx, || FLAT.draw(&dx, Some(&graph), false));
        let expected = [0, 1, 2].map(|i| {
            let color = light[i] * unorm(texel)[i] + shine[i];
            (color * opacity + back[i] * (1.0 - opacity)) * 255.0
        });
        assert_blended(image.pixel(10, 10), expected);
        // 透明な部分には、光沢も出ない。
        let image = render(&dx, || FLAT.draw(&dx, Some(&clear_graph), true));
        assert_pixels(&image, |_, _| BACK);

        // 奥行きが50の面で、フォグの色と半分ずつ混ざる。
        dx.set_draw_blend_mode(BlendMode::NoBlend, 0);
        dx.set_fog_enable(true);
        dx.set_fog_color(10, 20, 200);
        dx.set_fog_start_end(25.0, 75.0).unwrap();
        let fog = unorm([10, 20, 200, 0]);
        let image = render(&dx, || FLAT.draw(&dx, None, false));
        assert_near(&image, |_, _| {
            [0, 1, 2].map(|i| (light[i] + shine[i] + fog[i]) / 2.0)
        });
    }
    dx.end().unwrap();
}

#[test]
fn 画素の間で補間した法線の長さを1に直す() {
    let _lock = common::lock();
    let dx = init();
    let model = parallel([dir_light(v(0.3, -0.2, 1.0))]);
    let _lights = model.apply(&dx);
    // 左の辺と右の辺の法線は、互いに90度違う。
    let normals = [v(-1.0, 0.0, -1.0), v(1.0, 0.0, -1.0)].map(unit);
    let corners = FLAT.corners();
    let vertices = [0, 1, 2, 3].map(|i| vertex(corners[i], normals[i % 2]));
    let image = render(&dx, || {
        dx.draw_polygon_indexed_3d(&vertices, &QUAD, None, false)
    });
    assert_near(&image, |x, y| {
        let u = (f64::from(x) + 0.5) / f64::from(WIDTH);
        let normal = normals[0] * (1.0 - u) + normals[1] * u;
        model.shade(FLAT.pixel(x, y), normal)
    });
    dx.end().unwrap();
}

#[test]
fn 色を4倍にするブレンドと乗算は光沢を足した色に掛かる() {
    let _lock = common::lock();
    let dx = init();
    let gray = |value| ColorF::new(value, value, value, 1.0);
    let model = parallel([LightSetting {
        diffuse: gray(0.1),
        specular: gray(0.2),
        ..dir_light(v(0.1, 0.2, 1.0))
    }]);
    let _lights = model.apply(&dx);
    let color = model.shade(FLAT.pixel(0, 0), FACING);
    // 4倍にしても、1を超えない成分がある。
    assert!(color.iter().any(|&value| value * 4.0 < 1.0), "{color:?}");
    let alpha = 128.0 / 255.0;
    for (blend_mode, param, expected) in [
        (BlendMode::AlphaX4, 255, color.map(|value| value * 4.0)),
        // 白い背景に掛ける。
        (
            BlendMode::MulAlpha,
            128,
            color.map(|value| 1.0 - alpha + value * alpha),
        ),
    ] {
        dx.set_draw_blend_mode(blend_mode, param);
        clear(&dx, WHITE);
        FLAT.draw(&dx, None, true).unwrap();
        let actual = screen(&dx).pixel(5, 5);
        for i in 0..3 {
            let expected = expected[i].min(1.0) * 255.0;
            assert!(
                (f64::from(actual[i]) - expected).abs() < 1.5,
                "{blend_mode:?} {actual:?} {expected}"
            );
        }
    }
    dx.end().unwrap();
}

#[test]
fn 図形の光沢の色には輝度が掛かり反転モードでも反転しない() {
    let _lock = common::lock();
    let dx = init();
    use_z_buffer(&dx);
    let half = ColorF::new(0.5, 0.5, 0.5, 1.0);
    let model = parallel([LightSetting {
        diffuse: half,
        specular: half,
        ..dir_light(v(0.1, 0.2, 1.0))
    }]);
    let _lights = model.apply(&dx);
    for blend_mode in [BlendMode::NoBlend, BlendMode::InvSrc] {
        for bright in [255, 128] {
            dx.set_draw_blend_mode(blend_mode, 255);
            dx.set_draw_bright(bright, bright, bright);
            let bright = f64::from(bright) / 255.0;
            let expected = Model {
                diffuse: model.diffuse.map(|value| match blend_mode {
                    BlendMode::InvSrc => 1.0 - value * bright,
                    _ => value * bright,
                }),
                specular: model.specular.map(|value| value * bright),
                ..model.clone()
            }
            .shade(ZERO, FACING);
            let image = render(&dx, || {
                let (pos1, pos2) = (ortho(0.0, 0.0, 40.0), ortho(64.0, 48.0, 60.0));
                dx.draw_cube_3d(pos1, pos2, SURFACE, true)
            });
            let actual = image.pixel(5, 5);
            for i in 0..3 {
                let expected = expected[i].min(1.0) * 255.0;
                // 図形の色と輝度の積は、8ビットに切り捨てる。
                assert!(
                    (f64::from(actual[i]) - expected).abs() < 2.0,
                    "{blend_mode:?} {bright} {actual:?} {expected}"
                );
            }
        }
    }
    dx.end().unwrap();
}

#[test]
fn マテリアルの色を頂点の色の代わりに使う() {
    let _lock = common::lock();
    let dx = init();
    let mut model = parallel([dir_light(v(0.3, 0.2, 1.0))]);
    model.material.diffuse = ColorF::new(0.3, 0.6, 1.5, 0.5);
    model.material.specular = ColorF::new(0.5, 0.1, 0.2, 0.0);
    model.material.ambient = ColorF::new(0.2, 0.3, 0.1, 0.0);
    model.material.emissive = ColorF::new(0.1, 0.05, 0.15, 0.0);
    model.global_ambient = ColorF::new(0.3, 0.1, 0.4, 0.0);
    let _lights = model.apply(&dx);
    let (from_vertex, from_material) = (
        (model.diffuse, model.specular),
        (rgb(model.material.diffuse), rgb(model.material.specular)),
    );
    let bright = (102, 204, 153);
    for pixel_lighting in [true, false] {
        dx.set_use_pixel_lighting(pixel_lighting);
        for use_diffuse in [true, false] {
            for use_specular in [true, false] {
                for bright in [(255, 255, 255), bright] {
                    dx.set_material_use_vert_dif_color(use_diffuse);
                    dx.set_material_use_vert_spc_color(use_specular);
                    dx.set_draw_bright(bright.0, bright.1, bright.2);
                    // 輝度は、どちらの色にも、環境光と自己発光の色にも掛かる。
                    let bright = unorm([bright.0, bright.1, bright.2, 0]);
                    let select = |use_vertex, vertex: [f64; 3], material: [f64; 3]| {
                        let color = if use_vertex { vertex } else { material };
                        [0, 1, 2].map(|i| color[i] * bright[i])
                    };
                    let dim = |color: ColorF| {
                        let [r, g, b] = [0, 1, 2].map(|i| (rgb(color)[i] * bright[i]) as f32);
                        ColorF::new(r, g, b, 0.0)
                    };
                    let expected = Model {
                        material: MaterialParam {
                            ambient: dim(model.material.ambient),
                            emissive: dim(model.material.emissive),
                            ..model.material
                        },
                        diffuse: select(use_diffuse, from_vertex.0, from_material.0),
                        specular: select(use_specular, from_vertex.1, from_material.1),
                        ..model.clone()
                    };
                    let image = render(&dx, || FLAT.draw(&dx, None, false));
                    let color = expected.shade(FLAT.pixel(0, 0), FACING);
                    // 頂点の色と輝度の積は、8ビットに切り捨てる。
                    let tolerance = if bright == [1.0; 3] { 0.65 } else { 2.0 };
                    let actual = image.pixel(5, 5);
                    for i in 0..3 {
                        let expected = color[i].min(1.0) * 255.0;
                        assert!(
                            (f64::from(actual[i]) - expected).abs() <= tolerance,
                            "{use_diffuse} {use_specular} {actual:?} {color:?}"
                        );
                    }
                }
            }
        }
    }

    // ライトを計算しないときも、面の色の選び方に従う。
    use_z_buffer(&dx);
    dx.set_draw_bright(255, 255, 255);
    dx.set_use_lighting(false);
    dx.set_material_use_vert_dif_color(false);
    let texel = [100, 200, 150, 255];
    let graph = opaque_graph(&dx, 1, &[texel]);
    let image = render(&dx, || FLAT.draw(&dx, Some(&graph), false));
    assert_near(&image, |_, _| {
        [0, 1, 2].map(|i| from_material.0[i] * unorm(texel)[i])
    });
    let cube = || {
        let (pos1, pos2) = (ortho(0.0, 0.0, 40.0), ortho(64.0, 48.0, 60.0));
        dx.draw_cube_3d(pos1, pos2, color(WHITE), true)
    };
    assert_near(&render(&dx, cube), |_, _| from_material.0);
    // 不透明度は、マテリアルのアルファと`param`の積になる。
    dx.set_draw_blend_mode(BlendMode::Alpha, 153);
    let image = render(&dx, cube);
    for (i, back) in unorm(BACK).into_iter().enumerate() {
        let expected = from_material.0[i].min(1.0) * 0.3 + back * 0.7;
        let actual = f64::from(image.pixel(5, 5)[i]);
        assert!((actual - expected * 255.0).abs() < 1.5, "{actual}");
    }
    // 色を反転するモードでは、単色の図形の色も反転する。
    dx.set_material_param(MaterialParam {
        diffuse: ColorF::new(0.25, 0.4, 1.5, 1.0),
        ..Default::default()
    })
    .unwrap();
    dx.set_draw_blend_mode(BlendMode::InvSrc, 255);
    let image = render(&dx, cube);
    let expected = [0.75, 0.6, 0.0];
    for (i, expected) in expected.into_iter().enumerate() {
        let actual = f64::from(image.pixel(5, 5)[i]);
        assert!((actual - expected * 255.0).abs() < 1.5, "{actual}");
    }
    // 画像を使うときは、画像の色だけを反転する。
    let image = render(&dx, || FLAT.draw(&dx, Some(&graph), true));
    for (i, material) in [0.25, 0.4, 1.5].into_iter().enumerate() {
        let expected = (material * (1.0 - unorm(texel)[i])).min(1.0);
        let actual = f64::from(image.pixel(5, 5)[i]);
        assert!((actual - expected * 255.0).abs() < 1.5, "{actual}");
    }
    dx.end().unwrap();
}

/// 光沢のある色。
const SURFACE: SurfaceColor = SurfaceColor {
    diffuse: ColorU8::new(DIFFUSE[0], DIFFUSE[1], DIFFUSE[2], 255),
    specular: ColorU8::new(SPECULAR[0], SPECULAR[1], SPECULAR[2], 255),
};

#[test]
fn 図形の面は外側を向く法線で照らす() {
    let _lock = common::lock();
    let dx = init();
    use_z_buffer(&dx);
    let model = parallel([
        dir_light(v(-0.5, -0.6, 0.7)),
        point_light(v(20.0, -15.0, 20.0), 300.0, [2.0, 0.0, 0.0]),
    ]);
    let _lights = model.apply(&dx);

    // 直方体の正面。
    let center = v(0.0, 0.0, 50.0);
    let half = v(28.2, 20.2, 10.0);
    let cubes = [CubeData {
        pos1: center + half,
        pos2: center - half,
        color: SURFACE,
    }];
    let single = render(&dx, || {
        dx.draw_cube_3d(center - half, center + half, SURFACE, true)
    });
    let set = render(&dx, || dx.draw_cube_set_3d(&cubes, true));
    assert_eq!(single, set);
    for (x, y) in [(5, 5), (32, 24), (58, 42)] {
        let mut position = FLAT.pixel(x, y);
        position.z = 40.0;
        let expected = model.shade(position, FACING).map(|value| value * 255.0);
        assert_color(single.pixel(x, y), expected, (x, y));
    }

    // 曲面は、細かく分けると、正確な法線に近付く。面を平らにした分の差を許す。
    let check = |name: &str, draw: &dyn Fn() -> Result<(), Error>, at: &dyn Fn(f64, f64) -> Hit| {
        let image = render(&dx, draw);
        let mut count = 0;
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let world = ortho(f64::from(x) + 0.5, f64::from(y) + 0.5, 0.0);
                let Some((position, normal)) = at(world.x, world.y) else {
                    continue;
                };
                let expected = model.shade(position, normal);
                let actual = image.pixel(x, y);
                for i in 0..3 {
                    let expected = expected[i].min(1.0) * 255.0;
                    assert!(
                        (f64::from(actual[i]) - expected).abs() < 2.0,
                        "{name} 画素({x}, {y}) {actual:?} {expected}"
                    );
                }
                count += 1;
            }
        }
        assert!(count > 300, "{count}");
    };
    // 縁は、面の角度が急で差が大きいので除く。
    let ball = |x: f64, y: f64, radius: f64| {
        let square = (x * x + y * y) / (radius * radius);
        (square < 0.8).then(|| v(x / radius, y / radius, -(1.0 - square).sqrt()))
    };
    check(
        "sphere",
        &|| dx.draw_sphere_3d(center, 20.0, 150, SURFACE, true),
        &|x, y| ball(x, y, 20.0).map(|normal| (center + normal * 20.0, normal)),
    );
    let side = v(15.0, 0.0, 0.0);
    check(
        "capsule",
        &|| dx.draw_capsule_3d(center - side, center + side, 12.0, 150, SURFACE, true),
        &|x, y| {
            let end = x.clamp(-15.0, 15.0);
            ball(x - end, y, 12.0).map(|normal| (center + v(end, 0.0, 0.0) + normal * 12.0, normal))
        },
    );
    // 円柱と、管の外側の面の法線は、軸に垂直になる。
    let round = |x: f64, y: f64| {
        (x.abs() < 14.0)
            .then(|| ball(0.0, y, 18.0))
            .flatten()
            .map(|normal| (center + v(x, 0.0, 0.0) + normal * 18.0, normal))
    };
    check(
        "cylinder",
        &|| dx.draw_cylinder_3d(center - side, center + side, 18.0, 200, SURFACE, true),
        &round,
    );
    check(
        "tube",
        &|| {
            dx.draw_tube_3d(
                center - side,
                center + side,
                (6.0, 18.0),
                200,
                SURFACE,
                true,
            )
        },
        &round,
    );
    // 円錐の側面の法線は、母線に垂直になる。頂点は左。頂点の近くは、隣の母線との間で法線が
    // 補間されず、分割の角度(1.4度)までずれるので除く。
    let slope = 18.0_f64 / 30.0;
    check(
        "cone",
        &|| dx.draw_cone_3d(center - side, center + side, 18.0, 255, SURFACE, true),
        &|x, y| {
            let radius = (x + 15.0) * slope;
            if !(8.0..17.5).contains(&radius) {
                return None;
            }
            let normal = ball(0.0, y, radius)?;
            Some((
                center + v(x, 0.0, 0.0) + normal * radius,
                normal + v(-slope, 0.0, 0.0),
            ))
        },
    );
    dx.end().unwrap();
}

/// 図形の表面の位置と法線。図形がなければ`None`。
type Hit = Option<(VectorD, VectorD)>;

#[test]
fn 端の面と管の内側と線の法線() {
    let _lock = common::lock();
    let dx = init();
    use_z_buffer(&dx);
    // 軸を視線と平行にして、端の面を正面から見る。
    let (near, far) = (v(0.0, 0.0, 30.0), v(0.0, 0.0, 60.0));
    let model = parallel([dir_light(v(0.3, -0.2, 1.0))]);
    let _lights = model.apply(&dx);
    let shade = |normal| {
        let color = model.shade(near, normal);
        color.map(|value: f64| value.min(1.0) * 255.0)
    };
    let facing = shade(FACING);
    for (near, far) in [(near, far), (far, near)] {
        let image = render(&dx, || {
            dx.draw_cylinder_3d(near, far, 15.0, 20, SURFACE, true)
        });
        assert_color(image.pixel(32, 24), facing, (32, 24));
        assert_color(image.pixel(40, 30), facing, (40, 30));
        let image = render(&dx, || {
            dx.draw_tube_3d(near, far, (8.0, 18.0), 20, SURFACE, true)
        });
        assert_color(image.pixel(32, 11), facing, (32, 11));
        // 円錐の底。頂点は奥にある。
        let image = render(&dx, || {
            dx.draw_cone_3d(
                v(0.0, 0.0, 60.0),
                v(0.0, 0.0, 30.0),
                15.0,
                20,
                SURFACE,
                true,
            )
        });
        assert_color(image.pixel(36, 24), facing, (36, 24));
    }

    // 線で描く端の円は、端の面の法線を使う。
    let is_drawn = |pixel: Rgba| pixel != BACK;
    let image = render(&dx, || {
        dx.draw_cylinder_3d(near, near + v(0.0, 0.0, 1e-3), 15.0, 20, SURFACE, false)
    });
    let drawn: Vec<_> = image
        .pixels
        .iter()
        .filter(|&&pixel| is_drawn(pixel))
        .collect();
    assert!(drawn.len() > 60);
    // 奥の円は、裏を向く。どちらかの色になる。
    let backward = shade(-FACING);
    for pixel in drawn {
        let near = |expected: [f64; 3]| {
            (0..3).all(|i| (f64::from(pixel[i]) - expected[i]).abs() <= TOLERANCE)
        };
        assert!(near(facing) || near(backward), "{pixel:?}");
    }

    // 管の内側の面は、軸の方を向く。管を割って見る代わりに、手前の面を描かないようにする。
    let half = v(25.0, 0.0, 0.0);
    let center = v(0.0, 0.0, 50.0);
    dx.set_use_back_culling(dxrust::Culling::Left);
    dx.set_camera_near_far(45.0, 100.0).unwrap();
    let image = render(&dx, || {
        dx.draw_tube_3d(
            center - half,
            center + half,
            (16.0, 18.0),
            200,
            SURFACE,
            true,
        )
    });
    // 奥の面の、画面の中央。内側の面は、カメラの方を向く。
    assert_color(
        image.pixel(32, 24),
        {
            let normal = unit(v(0.0, 0.5, -16.0));
            shade(normal)
        },
        (32, 24),
    );
    dx.end().unwrap();
}

#[test]
fn 軸に沿った光は円柱の側面に当たらない() {
    let _lock = common::lock();
    let dx = init();
    let _lights = matte([dir_light(v(1.0, 0.0, 0.0))]).apply(&dx);
    let half = v(25.0, 0.0, 0.0);
    let center = v(0.0, 0.0, 50.0);
    let red = color([255, 0, 0, 255]);
    let cylinder = render(&dx, || {
        dx.draw_cylinder_3d(center - half, center + half, 15.0, 30, red, true)
    });
    let tube = render(&dx, || {
        dx.draw_tube_3d(center - half, center + half, (5.0, 15.0), 30, red, true)
    });
    for image in [cylinder, tube] {
        for x in 10..54 {
            assert_eq!(image.pixel(x, 24), BLACK, "{x}");
        }
    }
    dx.end().unwrap();
}

#[test]
fn ワールド行列で面を変形しても法線は面に垂直になる() {
    let _lock = common::lock();
    let dx = init();
    let model = parallel([dir_light(v(0.5, -0.4, 0.9))]);
    let _lights = model.apply(&dx);
    // 法線は、面が左上、右上、左下の順に時計回りに見える側を向く。
    let corners = [
        v(-1.0, 1.0, 0.2),
        v(1.0, 1.0, 0.9),
        v(-1.0, -1.0, -0.5),
        v(1.0, -1.0, 0.2),
    ];
    let face = |[a, b, c, _]: [VectorD; 4]| unit((b - a).cross(c - a));
    let vertices = corners.map(|corner| vertex(corner, face(corners)));
    let translation = MatrixD::translation(v(0.0, 0.0, 50.0));
    let shear = {
        let mut matrix = MatrixD::scaling(v(40.0, 40.0, 10.0));
        matrix.m[0][2] = 7.0;
        matrix.m[1][0] = -5.0;
        matrix
    };
    for (matrix, flipped) in [
        (MatrixD::scaling(v(40.0, 40.0, 40.0)), false),
        (MatrixD::scaling(v(40.0, 90.0, 5.0)), false),
        (
            MatrixD::rotation_z(1.0) * MatrixD::scaling(v(70.0, 45.0, 20.0)),
            false,
        ),
        (shear, false),
        // 反転すると、頂点の回る向きは変わるが、法線は面と一緒に反転する。
        (MatrixD::scaling(v(-40.0, 40.0, 9.0)), true),
        (MatrixD::scaling(v(40.0, 40.0, 0.0)), false),
        (
            MatrixD::scaling(v(1e-150, 1e-150, 1e-150)) * MatrixD::scaling(v(4e151, 4e151, 9e150)),
            false,
        ),
    ] {
        let matrix = matrix * translation;
        dx.set_transform_to_world(matrix).unwrap();
        let image = render(&dx, || {
            dx.draw_polygon_indexed_3d(&vertices, &QUAD, None, false)
        });
        let normal = face(corners.map(|corner| corner.transform(&matrix)));
        let normal = if flipped { -normal } else { normal };
        assert!(normal.z < 0.0);
        let expected = model.shade(ZERO, normal).map(|value| value * 255.0);
        assert_color(image.pixel(32, 24), expected, (32, 24));
    }
    dx.end().unwrap();
}

#[test]
fn 原点から遠くてもライトの位置がずれない() {
    let _lock = common::lock();
    let dx = init();
    let light = point_light(v(5.2, -3.1, 41.0), 30.0, [1.0, 0.01, 0.0]);
    let expected = FLAT.check(&dx, &parallel([light]));
    let far = v(1e9, -3e9, 2e9);
    dx.set_camera_position_and_target_up_vec_y(far, far + v(0.0, 0.0, 1.0))
        .unwrap();
    let position = light.position + far;
    let _lights = parallel([LightSetting { position, ..light }]).apply(&dx);
    let vertices = FLAT.corners().map(|corner| vertex(corner + far, FACING));
    let image = render(&dx, || {
        dx.draw_polygon_indexed_3d(&vertices, &QUAD, None, false)
    });
    assert_near(&image, |x, y| {
        expected.pixel(x, y)[..3]
            .iter()
            .map(|&value| f64::from(value) / 255.0)
            .collect::<Vec<_>>()
            .try_into()
            .unwrap()
    });
    dx.end().unwrap();
}

#[test]
fn 点と線と三角形とビルボードはライトとマテリアルの影響を受けない() {
    let _lock = common::lock();
    let dx = init();
    let graph = opaque_graph(&dx, 1, &[[10, 200, 60, 255]]);
    let draw = || {
        render(&dx, || {
            let red = color([255, 0, 0, 255]);
            dx.draw_pixel_3d(ortho(3.5, 3.5, 50.0), red)?;
            dx.draw_line_3d(ortho(5.5, 5.5, 50.0), ortho(30.3, 5.5, 50.0), red)?;
            dx.draw_triangle_3d(
                ortho(10.25, 10.25, 50.0),
                ortho(30.25, 10.25, 50.0),
                ortho(10.25, 30.25, 50.0),
                red,
                true,
            )?;
            let style = BillboardStyle {
                size: 14.0,
                ..Default::default()
            };
            dx.draw_billboard_3d(ortho(50.2, 20.3, 50.0), &style, &graph, false)?;
            dx.draw_graph_3d(ortho(40.0, 40.0, 50.0), &graph, false)
        })
    };
    let expected = draw();
    assert_eq!(expected.pixel(12, 12), [255, 0, 0, 255]);
    assert_eq!(expected.pixel(50, 20), [10, 200, 60, 255]);
    dx.set_use_lighting(true);
    dx.set_material_use_vert_dif_color(false);
    dx.set_material_use_vert_spc_color(false);
    assert_eq!(draw(), expected);
    dx.end().unwrap();
}

#[test]
fn 描いた後の設定の変更は前の図形に影響しない() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(true);
    use_z_buffer(&dx);
    dx.change_light_type_dir(v(0.0, 0.0, 1.0)).unwrap();
    let red = color([255, 0, 0, 255]);
    let cube = |left: f64| {
        dx.draw_cube_3d(
            ortho(left + 0.2, 40.2, 40.0),
            ortho(left + 9.8, 8.2, 60.0),
            red,
            true,
        )
        .unwrap();
    };
    let level = |level: f32| {
        dx.set_light_dif_color(ColorF::new(level, level, level, 1.0))
            .unwrap();
    };
    clear(&dx, BACK);
    level(1.0);
    cube(0.0);
    level(0.6);
    cube(10.0);
    dx.set_use_lighting(false);
    cube(20.0);
    dx.set_use_lighting(true);
    cube(30.0);
    dx.set_use_half_lambert_lighting(true);
    dx.change_light_type_dir(v(0.0, 1.0, 0.0)).unwrap();
    cube(40.0);
    dx.set_light_enable(false);
    cube(50.0);
    let image = screen(&dx);
    // 255 * 0.6と、255 * 0.6 * 0.25。
    for (x, red) in [(5, 255), (15, 153), (25, 255), (35, 153), (45, 38), (55, 0)] {
        assert_eq!(image.pixel(x, 24), [red, 0, 0, 255], "{x}");
    }

    // 同じ設定で続けて描く図形は、1回にまとまる。2D描画を挟むと分かれる。
    dx.screen_flip().unwrap();
    cube(0.0);
    // 同じ値を設定しても、分かれない。
    dx.set_light_enable(false);
    cube(10.0);
    dx.screen_flip().unwrap();
    assert_eq!(dx.draw_call_count(), 1);
    cube(0.0);
    dx.set_light_enable(true);
    cube(10.0);
    dx.screen_flip().unwrap();
    assert_eq!(dx.draw_call_count(), 2);
    dx.end().unwrap();
}

#[test]
fn カメラを動かしてもライトはワールド座標にとどまる() {
    let _lock = common::lock();
    let dx = init();
    let light = point_light(v(5.2, -3.1, 41.0), 30.0, [1.0, 0.01, 0.0]);
    let _lights = matte([light]).apply(&dx);
    let first = render(&dx, || FLAT.draw(&dx, None, false));
    // カメラが右に10動くと、光は左に10画素ずれて映る。
    dx.set_camera_position_and_target_up_vec_y(v(10.0, 0.0, 0.0), v(10.0, 0.0, 1.0))
        .unwrap();
    let moved = render(&dx, || FLAT.draw(&dx, None, false));
    for y in 0..HEIGHT {
        for x in 10..WIDTH {
            let (a, b) = (first.pixel(x, y), moved.pixel(x - 10, y));
            assert!(
                (0..3).all(|i| a[i].abs_diff(b[i]) <= 1),
                "({x}, {y}) {a:?} {b:?}"
            );
        }
    }
    dx.end().unwrap();
}

#[test]
fn 既定の状態でライトが当たる() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    assert!(dx.use_lighting() && dx.light_enable());
    // 既定のカメラでは、Z = 0の面の座標が画素の位置になる。
    let color = color([255, 128, 0, 255]);
    use_z_buffer(&dx);
    dx.draw_cube_3d(v(-10.0, -10.0, 0.0), v(80.0, 60.0, 50.0), color, true)
        .unwrap();
    // 光は(1, -1, 1)の向きに進み、正面の面には1/√3が掛かる。
    let level = 3.0_f64.sqrt().recip();
    let expected = [255.0 * level, 128.0 * level, 0.0];
    assert_color(screen(&dx).pixel(32, 24), expected, (32, 24));
    dx.end().unwrap();
}

#[test]
fn 極端な値でも色が決まる() {
    let _lock = common::lock();
    let dx = init();
    let base = point_light(v(0.0, 0.0, 30.0), 1000.0, [1.0, 0.0, 0.0]);
    let draw = |model: &Model, normal: VectorD| {
        let _lights = model.apply(&dx);
        let vertices = FLAT.corners().map(|corner| vertex(corner, normal));
        render(&dx, || {
            dx.draw_polygon_indexed_3d(&vertices, &QUAD, None, false)
        })
    };
    for pixel_lighting in [true, false] {
        dx.set_use_pixel_lighting(pixel_lighting);
        // 法線の長さが0なら、光が真横から当たるときと同じ。
        let image = draw(&parallel([base]), ZERO);
        assert_pixels(&image, |_, _| BLACK);
        let mut half_lambert = matte([dir_light(FACING)]);
        half_lambert.half_lambert = true;
        let image = draw(&half_lambert, ZERO);
        // 200 * 0.9 / 4、150 * 0.7 / 4、100 * 0.5 / 4。
        assert_color(image.pixel(0, 0), [45.0, 26.25, 12.5 + 0.1], (0, 0));

        // 法線の長さは、どれだけ大きくても小さくてもよい。
        let expected = draw(&parallel([base]), FACING);
        for length in [1e300, 1e-300] {
            assert_eq!(draw(&parallel([base]), FACING * length), expected);
        }

        // 最も明るい光と最も弱い減衰でも、あふれて黒くならない。
        let most = ColorF::new(1e6, 1e6, 1e6, 1e6);
        let mut brightest = parallel(
            [LightSetting {
                diffuse: most,
                specular: most,
                ambient: most,
                range_atten: LightRangeAtten {
                    range: f32::MAX,
                    atten0: f32::MIN_POSITIVE,
                    atten1: 0.0,
                    atten2: 0.0,
                },
                ..base
            }; 6],
        );
        brightest.material.ambient = most;
        brightest.global_ambient = most;
        for power in [0.0, f32::MAX] {
            brightest.material.power = power;
            assert_pixels(&draw(&brightest, FACING), |_, _| WHITE);
        }
        // 係数がどれだけ大きくても、光が弱まるだけになる。
        let mut dark = parallel([base]);
        dark.lights[0].range_atten = LightRangeAtten {
            range: f32::MAX,
            atten0: f32::MAX,
            atten1: f32::MAX,
            atten2: f32::MAX,
        };
        assert_pixels(&draw(&dark, FACING), |_, _| BLACK);
        // 遠すぎる光は届かない。
        for distance in [1e17, 1e30, 1e300] {
            let mut far = parallel([base]);
            far.lights[0].position = v(0.0, 0.0, -distance);
            far.lights[0].range_atten.range = 1e16;
            assert_pixels(&draw(&far, FACING), |_, _| BLACK);
        }
        // 届く距離に上限がなければ、弱まらない光はどれだけ遠くからでも届く。
        let mut far = matte([base]);
        far.lights[0].position = v(0.0, 0.0, -1e15);
        far.lights[0].range_atten.range = f32::MAX;
        let image = draw(&far, FACING);
        assert_color(image.pixel(3, 3), [180.0, 105.0, 50.0], (3, 3));
    }
    // 光が面の上にあっても、ほかの画素の色は決まる。
    dx.set_use_pixel_lighting(true);
    let mut on_surface = matte([base]);
    on_surface.lights[0].position = FLAT.pixel(20, 20);
    on_surface.half_lambert = true;
    let image = draw(&on_surface, FACING);
    assert_color(image.pixel(30, 30), [45.0, 26.25, 12.6], (30, 30));
    assert_color(image.pixel(20, 20), [45.0, 26.25, 12.6], (20, 20));
    dx.end().unwrap();
}

#[test]
fn 既定のライトとハンドルは同じように設定できる() {
    let _lock = common::lock();
    // 描画を使わない設定でも、値を変えて取得できる。
    let dx = builder().not_draw(true).init().unwrap();
    let created = dx.create_dir_light_handle(v(1.0, -1.0, 1.0)).unwrap();
    let default = dx.enabled_light_handles()[0].clone();
    assert_ne!(default, created);
    let near = |a: VectorD, b: VectorD| assert!((a - b).size() < 1e-12, "{a:?} {b:?}");
    let one = ColorF::new(1.0, 1.0, 1.0, 1.0);
    for light in [&default, &created] {
        assert_eq!(dx.light_type_handle(light), Ok(LightType::Directional));
        assert_eq!(dx.light_enable_handle(light), Ok(true));
        assert_eq!(dx.light_dif_color_handle(light), Ok(one));
        assert_eq!(dx.light_spc_color_handle(light), Ok(one));
        let ambient = ColorF::new(0.33, 0.33, 0.33, 0.33);
        assert_eq!(dx.light_amb_color_handle(light), Ok(ambient));
        near(
            dx.light_direction_handle(light).unwrap(),
            unit(v(1.0, -1.0, 1.0)),
        );
        assert_eq!(dx.light_position_handle(light), Ok(ZERO));
        let range_atten = LightRangeAtten {
            range: 2000.0,
            atten0: 0.1,
            atten1: 0.0,
            atten2: 0.0,
        };
        assert_eq!(dx.light_range_atten_handle(light), Ok(range_atten));
        assert_eq!(dx.light_angle_handle(light), Ok((2.0, 2.0)));
    }

    // 既定のライトの関数は、既定のライトだけを変える。
    let colors = [0.1, 0.2, 0.3].map(|value| ColorF::new(value, 2.0, -1.0, 0.5));
    let range_atten = LightRangeAtten {
        range: 5.0,
        atten0: 0.0,
        atten1: 0.0,
        atten2: 3.0,
    };
    dx.set_light_dif_color(colors[0]).unwrap();
    dx.set_light_spc_color(colors[1]).unwrap();
    dx.set_light_amb_color(colors[2]).unwrap();
    dx.set_light_direction(v(0.0, 3.0, 4.0)).unwrap();
    dx.set_light_position(Vector::new(1.0, 2.0, 3.0)).unwrap();
    dx.set_light_range_atten(range_atten).unwrap();
    dx.set_light_angle(1.5, 0.5).unwrap();
    dx.set_light_enable(false);
    let check_default = |light_type| {
        assert_eq!(dx.light_type(), light_type);
        assert_eq!(dx.light_type_handle(&default), Ok(light_type));
        assert!(!dx.light_enable());
        assert_eq!(dx.light_dif_color(), colors[0]);
        assert_eq!(dx.light_dif_color_handle(&default), Ok(colors[0]));
        assert_eq!(dx.light_spc_color(), colors[1]);
        assert_eq!(dx.light_spc_color_handle(&default), Ok(colors[1]));
        assert_eq!(dx.light_amb_color(), colors[2]);
        assert_eq!(dx.light_amb_color_handle(&default), Ok(colors[2]));
        near(dx.light_direction(), v(0.0, 0.6, 0.8));
        assert_eq!(dx.light_position(), v(1.0, 2.0, 3.0));
        assert_eq!(dx.light_range_atten(), range_atten);
        assert_eq!(dx.light_angle(), (1.5, 0.5));
    };
    check_default(LightType::Directional);
    assert_eq!(dx.enabled_light_handles(), std::slice::from_ref(&created));
    assert_eq!(dx.light_dif_color_handle(&created), Ok(one));
    assert_eq!(dx.light_angle_handle(&created), Ok((2.0, 2.0)));

    // 種類を変えても、ほかの設定は残る。
    for light_type in [LightType::Point, LightType::Spot] {
        dx.set_light_type_handle(&default, light_type).unwrap();
        check_default(light_type);
    }
    dx.change_light_type_point(v(1.0, 2.0, 3.0), range_atten)
        .unwrap();
    check_default(LightType::Point);
    dx.change_light_type_spot(v(1.0, 2.0, 3.0), v(0.0, 6.0, 8.0), 1.5, 0.5, range_atten)
        .unwrap();
    check_default(LightType::Spot);
    dx.change_light_type_dir(v(0.0, 6.0, 8.0)).unwrap();
    check_default(LightType::Directional);

    // ハンドルの関数は、そのライトだけを変える。複製は、同じライトを指す。
    let copy = created.clone();
    dx.set_light_type_handle(&copy, LightType::Spot).unwrap();
    dx.set_light_enable_handle(&copy, false).unwrap();
    dx.set_light_dif_color_handle(&copy, colors[2]).unwrap();
    dx.set_light_spc_color_handle(&copy, colors[0]).unwrap();
    dx.set_light_amb_color_handle(&copy, colors[1]).unwrap();
    dx.set_light_direction_handle(&copy, v(0.0, 0.0, -2.0))
        .unwrap();
    dx.set_light_position_handle(&copy, v(9.0, 8.0, 7.0))
        .unwrap();
    dx.set_light_range_atten_handle(&copy, LightRangeAtten::default())
        .unwrap();
    dx.set_light_angle_handle(&copy, 1.25, 0.25).unwrap();
    assert_eq!(dx.light_type_handle(&created), Ok(LightType::Spot));
    assert_eq!(dx.light_enable_handle(&created), Ok(false));
    assert_eq!(dx.light_dif_color_handle(&created), Ok(colors[2]));
    assert_eq!(dx.light_spc_color_handle(&created), Ok(colors[0]));
    assert_eq!(dx.light_amb_color_handle(&created), Ok(colors[1]));
    assert_eq!(dx.light_direction_handle(&created), Ok(v(0.0, 0.0, -1.0)));
    assert_eq!(dx.light_position_handle(&created), Ok(v(9.0, 8.0, 7.0)));
    assert_eq!(
        dx.light_range_atten_handle(&created),
        Ok(LightRangeAtten::default())
    );
    assert_eq!(dx.light_angle_handle(&created), Ok((1.25, 0.25)));
    check_default(LightType::Directional);
    dx.end().unwrap();
}

#[test]
fn 作る関数は種類と引数を設定する() {
    let _lock = common::lock();
    let dx = builder().not_draw(true).init().unwrap();
    let range_atten = LightRangeAtten {
        range: 7.0,
        atten0: 1.0,
        atten1: 2.0,
        atten2: 3.0,
    };
    let position = Vector::new(1.0, 2.0, 3.0);
    let point = dx.create_point_light_handle(position, range_atten).unwrap();
    let spot = dx
        .create_spot_light_handle(position, Vector::new(0.0, 0.0, 9.0), 1.5, 1.0, range_atten)
        .unwrap();
    assert_eq!(dx.light_type_handle(&point), Ok(LightType::Point));
    assert_eq!(dx.light_type_handle(&spot), Ok(LightType::Spot));
    for light in [&point, &spot] {
        assert_eq!(dx.light_position_handle(light), Ok(v(1.0, 2.0, 3.0)));
        assert_eq!(dx.light_range_atten_handle(light), Ok(range_atten));
        assert_eq!(dx.light_enable_handle(light), Ok(true));
    }
    assert_eq!(dx.light_direction_handle(&spot), Ok(v(0.0, 0.0, 1.0)));
    assert_eq!(dx.light_angle_handle(&spot), Ok((1.5, 1.0)));
    dx.end().unwrap();
}

#[test]
fn ライトの情報をログに出力する() {
    let _lock = common::lock();
    let dir = common::TempDir::new();
    let dx = builder()
        .out_application_log_valid_flag(true)
        .application_log_save_directory(&dir.0)
        .init()
        .unwrap();
    let _sun = dx.create_dir_light_handle(FACING).unwrap();
    let lamp = dx
        .create_point_light_handle(FACING, LightRangeAtten::default())
        .unwrap();
    dx.set_light_enable_handle(&lamp, false).unwrap();
    dx.dump_handle_info(HandleType::Light).unwrap();
    let log = std::fs::read(dir.0.join("Log.txt")).unwrap();
    let log = String::from_utf8_lossy(&log).into_owned();
    let lines: Vec<_> = log.lines().rev().take(3).collect();
    // 既定のライトは出力しない。
    assert!(
        lines[2].ends_with("Light 0: 種類 Directional、有効"),
        "{log}"
    );
    assert!(lines[1].ends_with("Light 1: 種類 Point、無効"), "{log}");
    assert!(lines[0].ends_with("Lightの合計: 2"), "{log}");
}

#[test]
fn ハンドルの数と所有者() {
    let _lock = common::lock();
    let dx = builder().init().unwrap();
    // 既定のライトは、作ったものではないので数えない。
    assert_eq!(dx.handle_num(HandleType::Light), 0);
    let light = dx.create_dir_light_handle(FACING).unwrap();
    let copy = light.clone();
    assert_eq!(format!("{light:?}"), "Light { .. }");
    assert_eq!(dx.handle_num(HandleType::Light), 1);
    drop(light);
    assert_eq!(dx.handle_num(HandleType::Light), 1);
    drop(copy);
    assert_eq!(dx.handle_num(HandleType::Light), 0);
    // `Dx`より後に破棄してもよい。
    let old = dx.create_dir_light_handle(FACING).unwrap();
    let old_default = dx.enabled_light_handles()[0].clone();
    dx.end().unwrap();

    let dx = builder().init().unwrap();
    assert_eq!(dx.handle_num(HandleType::Light), 0);
    let expected = Error::HandleOwnerMismatch;
    let color = ColorF::default();
    let range_atten = LightRangeAtten::default();
    for old in [&old, &old_default] {
        for result in [
            dx.set_light_type_handle(old, LightType::Spot),
            dx.set_light_enable_handle(old, true),
            dx.set_light_dif_color_handle(old, color),
            dx.set_light_spc_color_handle(old, color),
            dx.set_light_amb_color_handle(old, color),
            dx.set_light_direction_handle(old, FACING),
            dx.set_light_position_handle(old, FACING),
            dx.set_light_range_atten_handle(old, range_atten),
            dx.set_light_angle_handle(old, 1.0, 1.0),
            dx.light_type_handle(old).map(drop),
            dx.light_enable_handle(old).map(drop),
            dx.light_dif_color_handle(old).map(drop),
            dx.light_spc_color_handle(old).map(drop),
            dx.light_amb_color_handle(old).map(drop),
            dx.light_direction_handle(old).map(drop),
            dx.light_position_handle(old).map(drop),
            dx.light_range_atten_handle(old).map(drop),
            dx.light_angle_handle(old).map(drop),
        ] {
            assert_eq!(result, Err(expected.clone()));
        }
    }
    dx.end().unwrap();
}

#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, name: &str) {
    assert!(
        matches!(&result, Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) if *actual == name),
        "{name}: {result:?}"
    );
}

#[test]
fn ライトの不正な値はエラーになり設定を変えない() {
    let _lock = common::lock();
    let dx = builder().not_draw(true).init().unwrap();
    let light = dx.create_dir_light_handle(v(0.0, 1.0, 0.0)).unwrap();
    let state = || {
        let state = |light: &Light| {
            (
                dx.light_type_handle(light).unwrap(),
                dx.light_dif_color_handle(light).unwrap(),
                dx.light_spc_color_handle(light).unwrap(),
                dx.light_amb_color_handle(light).unwrap(),
                dx.light_direction_handle(light).unwrap(),
                dx.light_position_handle(light).unwrap(),
                dx.light_range_atten_handle(light).unwrap(),
                dx.light_angle_handle(light).unwrap(),
            )
        };
        dx.enabled_light_handles()
            .iter()
            .map(state)
            .collect::<Vec<_>>()
    };
    let before = state();
    assert_eq!(before.len(), 2);
    let ok = LightRangeAtten::default();
    let good = v(1.0, 2.0, 3.0);
    let non_finite = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    let vectors = non_finite
        .into_iter()
        .flat_map(|bad| [v(bad, 1.0, 1.0), v(1.0, bad, 1.0), v(1.0, 1.0, bad)]);
    for bad in vectors.clone().chain([ZERO]) {
        let name = "direction";
        assert_invalid(dx.change_light_type_dir(bad), name);
        assert_invalid(dx.change_light_type_spot(good, bad, 1.0, 1.0, ok), name);
        assert_invalid(dx.set_light_direction(bad), name);
        assert_invalid(dx.set_light_direction_handle(&light, bad), name);
        assert_invalid(dx.create_dir_light_handle(bad), name);
        assert_invalid(dx.create_spot_light_handle(good, bad, 1.0, 1.0, ok), name);
    }
    for bad in vectors {
        let name = "position";
        assert_invalid(dx.change_light_type_spot(bad, good, 1.0, 1.0, ok), name);
        assert_invalid(dx.change_light_type_point(bad, ok), name);
        assert_invalid(dx.set_light_position(bad), name);
        assert_invalid(dx.set_light_position_handle(&light, bad), name);
        assert_invalid(dx.create_spot_light_handle(bad, good, 1.0, 1.0, ok), name);
        assert_invalid(dx.create_point_light_handle(bad, ok), name);
    }
    let above = |value: f32| f32::from_bits(value.to_bits() + 1);
    let tau = std::f32::consts::TAU;
    for (out_angle, in_angle, name) in [
        (-0.1, 0.0, "out_angle"),
        (above(tau), 0.0, "out_angle"),
        (f32::NAN, 0.0, "out_angle"),
        (f32::INFINITY, 0.0, "out_angle"),
        (1.0, -0.1, "in_angle"),
        (1.0, above(1.0), "in_angle"),
        (1.0, f32::NAN, "in_angle"),
    ] {
        assert_invalid(
            dx.change_light_type_spot(good, good, out_angle, in_angle, ok),
            name,
        );
        assert_invalid(dx.set_light_angle(out_angle, in_angle), name);
        assert_invalid(dx.set_light_angle_handle(&light, out_angle, in_angle), name);
        assert_invalid(
            dx.create_spot_light_handle(good, good, out_angle, in_angle, ok),
            name,
        );
    }
    let mut bad_attens = vec![
        LightRangeAtten { atten0: 0.0, ..ok },
        // 非正規化数だけでは、GPUで分母が0になる。
        LightRangeAtten {
            atten0: 0.0,
            atten2: f32::MIN_POSITIVE / 2.0,
            ..ok
        },
    ];
    for bad in [f32::NAN, f32::INFINITY, -0.1] {
        bad_attens.extend([
            LightRangeAtten { range: bad, ..ok },
            LightRangeAtten { atten0: bad, ..ok },
            LightRangeAtten { atten1: bad, ..ok },
            LightRangeAtten { atten2: bad, ..ok },
        ]);
    }
    for bad in bad_attens {
        let name = "range_atten";
        assert_invalid(dx.change_light_type_spot(good, good, 1.0, 1.0, bad), name);
        assert_invalid(dx.change_light_type_point(good, bad), name);
        assert_invalid(dx.set_light_range_atten(bad), name);
        assert_invalid(dx.set_light_range_atten_handle(&light, bad), name);
        assert_invalid(dx.create_spot_light_handle(good, good, 1.0, 1.0, bad), name);
        assert_invalid(dx.create_point_light_handle(good, bad), name);
    }
    for bad in bad_colors() {
        assert_invalid(dx.set_light_dif_color(bad), "color");
        assert_invalid(dx.set_light_spc_color(bad), "color");
        assert_invalid(dx.set_light_amb_color(bad), "color");
        assert_invalid(dx.set_light_dif_color_handle(&light, bad), "color");
        assert_invalid(dx.set_light_spc_color_handle(&light, bad), "color");
        assert_invalid(dx.set_light_amb_color_handle(&light, bad), "color");
        assert_invalid(dx.set_global_ambient_light(bad), "color");
    }
    assert_eq!(state(), before);
    assert_eq!(dx.handle_num(HandleType::Light), 1);
    assert_eq!(dx.global_ambient_light(), ColorF::default());

    // 範囲の端の値は設定できる。
    dx.set_light_angle(tau, tau).unwrap();
    dx.set_light_angle(0.0, 0.0).unwrap();
    for limit in [1e6, -1e6] {
        dx.set_light_dif_color(ColorF::new(limit, limit, limit, limit))
            .unwrap();
    }
    // 長さの2乗が表せない向きでもよい。
    for length in [1e200, 1e-200] {
        dx.change_light_type_dir(v(0.0, length, 0.0)).unwrap();
        assert_eq!(dx.light_direction(), v(0.0, 1.0, 0.0));
    }
    dx.end().unwrap();
}

fn bad_colors() -> Vec<ColorF> {
    let good = ColorF::new(1.0, 1.0, 1.0, 1.0);
    [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        1000000.1,
        -1000000.1,
    ]
    .into_iter()
    .flat_map(|bad| {
        [
            ColorF { r: bad, ..good },
            ColorF { g: bad, ..good },
            ColorF { b: bad, ..good },
            ColorF { a: bad, ..good },
        ]
    })
    .collect()
}

#[test]
fn マテリアルの設定を変えて取得する() {
    let _lock = common::lock();
    let dx = builder().not_draw(true).init().unwrap();
    let default = MaterialParam {
        diffuse: ColorF::new(0.8, 0.8, 0.8, 1.0),
        ambient: ColorF::new(0.0, 0.0, 0.0, 0.0),
        specular: ColorF::new(0.8, 0.8, 0.8, 0.0),
        emissive: ColorF::new(0.0, 0.0, 0.0, 0.0),
        power: 20.0,
    };
    assert_eq!(MaterialParam::default(), default);
    assert_eq!(dx.material_param(), default);
    let flags = || {
        [
            dx.use_lighting(),
            dx.use_pixel_lighting(),
            dx.material_use_vert_dif_color(),
            dx.material_use_vert_spc_color(),
            dx.use_specular(),
            dx.use_light_angle_attenuation(),
            dx.use_half_lambert_lighting(),
        ]
    };
    let initial = [true, true, true, true, true, true, false];
    assert_eq!(flags(), initial);
    let setters: [fn(&Dx, bool); 7] = [
        Dx::set_use_lighting,
        Dx::set_use_pixel_lighting,
        Dx::set_material_use_vert_dif_color,
        Dx::set_material_use_vert_spc_color,
        Dx::set_use_specular,
        Dx::set_use_light_angle_attenuation,
        Dx::set_use_half_lambert_lighting,
    ];
    for (i, set) in setters.into_iter().enumerate() {
        set(&dx, !initial[i]);
        let mut expected = initial;
        expected[i] = !initial[i];
        assert_eq!(flags(), expected, "{i}");
        set(&dx, initial[i]);
        assert_eq!(flags(), initial, "{i}");
    }
    assert_eq!(dx.global_ambient_light(), ColorF::new(0.0, 0.0, 0.0, 0.0));
    let ambient = ColorF::new(0.1, 0.2, 3.0, 0.4);
    dx.set_global_ambient_light(ambient).unwrap();
    assert_eq!(dx.global_ambient_light(), ambient);

    let param = MaterialParam {
        diffuse: ColorF::new(0.1, 0.2, 0.3, 0.4),
        ambient: ColorF::new(0.5, 0.6, 0.7, 0.8),
        specular: ColorF::new(0.9, 1.0, 1.1, 1.2),
        emissive: ColorF::new(1.3, 1.4, 1.5, 1.6),
        power: 0.0,
    };
    dx.set_material_param(param).unwrap();
    assert_eq!(dx.material_param(), param);
    for power in [-0.1, f32::NAN, f32::INFINITY] {
        assert_invalid(
            dx.set_material_param(MaterialParam { power, ..default }),
            "param",
        );
    }
    for bad in bad_colors() {
        for bad in [
            MaterialParam {
                diffuse: bad,
                ..default
            },
            MaterialParam {
                ambient: bad,
                ..default
            },
            MaterialParam {
                specular: bad,
                ..default
            },
            MaterialParam {
                emissive: bad,
                ..default
            },
        ] {
            assert_invalid(dx.set_material_param(bad), "param");
        }
    }
    assert_eq!(dx.material_param(), param);
    dx.end().unwrap();
}

#[test]
fn 描画先を替えてもライトとマテリアルの設定が残る() {
    let _lock = common::lock();
    let dx = init();
    let model = matte([dir_light(v(0.0, 0.0, 1.0))]);
    let _lights = model.apply(&dx);
    let target = dx.make_screen(WIDTH, HEIGHT, true).unwrap();
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    dx.set_use_lighting(true);
    clear(&dx, BACK);
    FLAT.draw(&dx, None, false).unwrap();
    let image = read_back_graph(&dx, &target, 0).unwrap();
    assert_near(&image, |x, y| model.shade(FLAT.pixel(x, y), FACING));
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    assert!(dx.use_lighting());
    assert_eq!(dx.enabled_light_handles().len(), 1);
    // 画面の大きさを変えても、ライトは消えない。
    dx.set_graph_mode(WIDTH, HEIGHT / 2).unwrap();
    assert_eq!(dx.enabled_light_handles().len(), 1);
    clear(&dx, BACK);
    let (pos1, pos2) = (v(-1e3, -1e3, 0.0), v(1e3, 1e3, 1.0));
    use_z_buffer(&dx);
    dx.draw_cube_3d(pos1, pos2, color(DIFFUSE), true).unwrap();
    let without_specular = Model {
        specular: [0.0; 3],
        ..model
    };
    let expected = without_specular
        .shade(ZERO, FACING)
        .map(|c| c.min(1.0) * 255.0);
    assert_color(screen(&dx).pixel(5, 5), expected, (5, 5));
    dx.end().unwrap();
}

#[test]
fn 鏡面反射光の色の既定値は黒になる() {
    let diffuse = ColorU8::new(1, 2, 3, 4);
    let expected = SurfaceColor {
        diffuse,
        specular: ColorU8::new(0, 0, 0, 255),
    };
    assert_eq!(SurfaceColor::from(diffuse), expected);
    assert_eq!(LightRangeAtten::default().range, 2000.0);
}
