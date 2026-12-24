//! モデルの材質の、2枚目以降の画像、トゥーンレンダリング、値を描く種類の描画の試験。
//!
//! 期待値は、原典の`MV1Default_PixelLighting_PS.hlsl`などの式を`Reference`に書き写し、手で決めた光の強さから計算する。
//! 原典と違う点は、`docs/differences.md`の「材質とテクスチャ」にある。

#![cfg(windows)]

mod common;

use common::{
    graph::{Rgba, alpha_graph, clear, opaque_graph, screen},
    model::{
        bone,
        f,
        layer,
        load,
        load_with_images,
        load_without_tangents,
        polygon,
        set_weights,
        source,
        texture,
    },
    scene::{HEIGHT, WIDTH, builder, ortho, set_ortho_camera, v},
};
use dxrust::{
    BlendMode,
    ChannelFormat,
    ChannelType,
    CmpType,
    ColorData,
    ColorF,
    DrawMode,
    DrawScreen,
    Dx,
    Error,
    Float2,
    FogMode,
    GradTexture,
    GraphOptions,
    MaterialBlendType,
    Matrix,
    MatrixD,
    Model,
    ModelDrawMode,
    ModelMaterialType,
    ScreenOptions,
    TextureAddressMode,
    VectorD,
    testing::{Image, read_back_graph_surface, read_back_shadow_map},
};
use dxrust_model::{
    DrawBlendMode,
    LayerBlendType,
    Material,
    MaterialLayer,
    MaterialToon,
    MaterialType,
    SourceMesh,
    SourceModel,
};

const BACK: Rgba = [90, 80, 70, 255];
const WHITE: Rgba = [255; 4];

/// 光の来る向きと面の法線の角度の余弦が0.8、鏡面反射光の角度の余弦が`HALF`になる、光の進む向き。
const LIGHT: VectorD = VectorD::new(0.6, 0.0, 0.8);
/// 視線の逆向き(0, 0, -1)と、光の来る向き(-0.6, 0, -0.8)の中間の向きと、法線(0, 0, -1)の角度の余弦。
const HALF: f64 = 0.948_683_298_050_513_8;

fn init() -> Dx {
    let dx = builder().init().unwrap();
    set_ortho_camera(&dx);
    dx.set_use_lighting(true);
    dx.set_light_direction(LIGHT).unwrap();
    dx
}

#[track_caller]
fn render(dx: &Dx, model: &Model) -> Image {
    clear(dx, BACK);
    dx.draw_model(model).unwrap();
    screen(dx)
}

fn color_f(rgba: Rgba) -> ColorF {
    let [r, g, b, a] = floats(rgba).map(|value| value as f32);
    ColorF::new(r, g, b, a)
}

fn floats(rgba: Rgba) -> [f64; 4] {
    rgba.map(|value| f64::from(value) / 255.0)
}

fn rgb([r, g, b, _]: [f64; 4]) -> [f64; 3] {
    [r, g, b]
}

fn zip(a: [f64; 3], b: [f64; 3], f: impl Fn(f64, f64) -> f64) -> [f64; 3] {
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
}

fn mul(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    zip(a, b, |a, b| a * b)
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    zip(a, b, |a, b| a + b)
}

fn lerp(a: f64, b: f64, rate: f64) -> f64 {
    a + (b - a) * rate
}

fn largest(color: [f64; 3]) -> f64 {
    color.into_iter().fold(0.0, f64::max)
}

fn saturate(color: [f64; 3]) -> [f64; 3] {
    color.map(|value| value.clamp(0.0, 1.0))
}

/// 画面の左から順に、幅8画素の8つの帯に分けた画面を覆う、`material`番目の材質の面。
///
/// 1組目の画像の座標は、横に0から1。2組目は、その左右を逆にしたもの。
fn bands() -> SourceMesh {
    let (w, h) = (f64::from(WIDTH), f64::from(HEIGHT));
    let points = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(x, y)| ortho(x, y, 50.0));
    let mut mesh = polygon(0, &points);
    mesh.uv_sets = vec![
        vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        vec![[1.0, 0.0], [0.0, 0.0], [0.0, 1.0], [1.0, 1.0]],
    ];
    for (index, corner) in mesh.faces[0].corners.iter_mut().enumerate() {
        corner.uvs = vec![index, index];
    }
    mesh
}

/// 名前の順に`images`を使う、`bands`の面のモデル。
fn model(dx: &Dx, material: Material, images: &[(&str, ColorData, &[Rgba])]) -> Model {
    let images: Vec<_> = images
        .iter()
        .map(|&(name, color_data, pixels)| (name, color_data, pixels.len() as u32, pixels))
        .collect();
    let source = SourceModel {
        textures: images.iter().map(|image| texture(image.0)).collect(),
        ..source(vec![bands()], vec![material])
    };
    load_with_images(dx, source, &images)
}

/// 帯ごとの色が、誤差1以内で`expected`と等しいことを確かめる。
///
/// 誤差は、画像の補間と`f32`の計算の丸めによる。
#[track_caller]
fn assert_bands(image: &Image, expected: impl Fn(usize) -> [f64; 4], label: &str) {
    for band in 0..8 {
        let expected = expected(band).map(|value| value.clamp(0.0, 1.0) * 255.0);
        for x in [0, 7] {
            let actual = image.pixel(band as u32 * 8 + x, 20);
            for (actual, expected) in actual.into_iter().zip(expected) {
                assert!(
                    (f64::from(actual) - expected).abs() <= 1.0,
                    "{label} {band}: {:?} {expected:?}",
                    image.pixel(band as u32 * 8 + x, 20)
                );
            }
        }
    }
}

/// 色を混ぜずに、アルファも含めて書き込む材質。どの色も、ほかの色と区別できる値にする。
fn overwrite() -> Material {
    Material {
        diffuse: color_f([200, 150, 100, 230]),
        ambient: color_f([30, 60, 20, 0]),
        specular: color_f([90, 120, 160, 0]),
        emissive: color_f([10, 5, 25, 0]),
        power: 6.0,
        draw_blend_mode: DrawBlendMode::NoBlend,
        ..Default::default()
    }
}

/// 面に当たる光。
#[derive(Clone, Copy)]
struct Lights {
    diffuse: [f64; 3],
    ambient: [f64; 3],
    specular: [f64; 3],
    global_ambient: [f64; 3],
    /// 光の当たる角度による、拡散光の強さ。
    angle: f64,
    /// 鏡面反射光の、角度による強さの底。
    half: f64,
}

impl Lights {
    const DEFAULT: Self = Self {
        diffuse: [0.9, 0.6, 0.75],
        ambient: [0.2, 0.3, 0.1],
        specular: [0.5, 1.0, 0.8],
        global_ambient: [0.4, 0.2, 0.3],
        angle: 0.8,
        half: HALF,
    };

    fn set(&self, dx: &Dx) {
        let color = |[r, g, b]: [f64; 3]| ColorF::new(r as f32, g as f32, b as f32, 1.0);
        dx.set_light_dif_color(color(self.diffuse)).unwrap();
        dx.set_light_amb_color(color(self.ambient)).unwrap();
        dx.set_light_spc_color(color(self.specular)).unwrap();
        dx.set_global_ambient_light(color(self.global_ambient))
            .unwrap();
    }
}

/// 原典のシェーダーの計算。色の成分は、0から1で最大の明るさ。
struct Reference<'a> {
    material: &'a Material,
    lights: Lights,
    /// 1枚目のディフューズマップの色。
    graph: [f64; 4],
    /// スペキュラマップの色。
    specular_map: Option<[f64; 4]>,
}

impl Reference<'_> {
    fn colors(&self) -> [[f64; 3]; 4] {
        let Material {
            diffuse,
            ambient,
            specular,
            emissive,
            ..
        } = self.material;
        [diffuse, ambient, specular, emissive]
            .map(|color| [color.r, color.g, color.b].map(f64::from))
    }

    /// `Material.Ambient_Emissive`と、ライトの環境光。
    fn ambient(&self) -> [f64; 3] {
        let [_, ambient, _, emissive] = self.colors();
        let fixed = add(mul(ambient, self.lights.global_ambient), emissive);
        // ライトの環境光には、`SetupLightInfo`が材質の色を掛ける。
        add(fixed, mul(ambient, self.lights.ambient))
    }

    /// `TotalSpecular`。
    fn specular(&self) -> [f64; 3] {
        let strength = self.lights.half.powf(self.material.power.into());
        self.lights.specular.map(|value| value * strength)
    }

    /// `g_Material.Specular`とスペキュラマップの積。
    fn specular_color(&self) -> [f64; 3] {
        let [_, _, specular, _] = self.colors();
        self.specular_map
            .map_or(specular, |map| mul(specular, rgb(map)))
    }

    fn alpha(&self) -> f64 {
        self.graph[3] * f64::from(self.material.diffuse.a)
    }

    /// 標準の材質。
    fn normal(&self) -> [f64; 4] {
        let [diffuse, ..] = self.colors();
        let light = self.lights.diffuse.map(|value| value * self.lights.angle);
        let total = add(mul(light, diffuse), self.ambient());
        let color = mul(rgb(self.graph), total);
        let [r, g, b] = add(color, mul(self.specular_color(), self.specular()));
        [r, g, b, self.alpha()]
    }

    /// `TOON == 1`の材質。`diffuse_grad`と`specular_grad`は、横の位置から、グラデーションの画像の色を返す。
    fn toon(
        &self,
        diffuse_grad: impl Fn(f64) -> [f64; 4],
        specular_grad: impl Fn(f64) -> [f64; 4],
    ) -> [f64; 4] {
        use MaterialBlendType::*;
        let toon = &self.material.toon;
        let [diffuse, ..] = self.colors();
        let light = self.lights.diffuse.map(|value| value * self.lights.angle);
        let vivid = |color: [f64; 3]| saturate(color).map(|value| value / largest(saturate(color)));
        let base = mul(mul(rgb(self.graph), vivid(light)), diffuse);
        let grad = diffuse_grad(largest(add(light, self.ambient())));
        let mut alpha = self.alpha();
        let color = match toon.diffuse_grad_blend_type {
            Translucent => zip(base, rgb(grad), |a, b| lerp(a, b, grad[3])),
            Modulate => {
                alpha *= grad[3];
                mul(base, rgb(grad))
            }
            // 原典は、乗算のほかを、すべて半透明と同じにする。
            Additive => add(base, rgb(grad)),
            None => base,
        };
        let total = self.specular();
        let grad = specular_grad(largest(total));
        let shine = mul(mul(rgb(grad), vivid(total)), self.specular_color());
        let shine_alpha = self.specular_map.map_or(grad[3], |map| map[3]);
        let [r, g, b] = match toon.specular_grad_blend_type {
            Additive => add(color, shine),
            Translucent => zip(color, shine, |a, b| lerp(a, b, shine_alpha)),
            Modulate => mul(color, shine),
            None => color,
        };
        [r, g, b, alpha]
    }

    /// `TOON == 2`の材質。`sphere`は、スフィアマップの色。
    fn toon2(&self, grad: impl Fn(f64) -> [f64; 4], sphere: Option<[f64; 4]>) -> [f64; 4] {
        use MaterialBlendType::*;
        let [diffuse, ..] = self.colors();
        let light = saturate(add(mul(self.lights.diffuse, diffuse), self.ambient()));
        let light = mul(light, rgb(grad(self.lights.angle)));
        let light = saturate(add(light, mul(self.specular_color(), self.specular())));
        let color = mul(light, rgb(self.graph));
        let mut alpha = self.alpha();
        let [r, g, b] = match (sphere, self.material.toon.sphere_map_blend_type) {
            (Some(sphere), Modulate) => {
                alpha *= sphere[3];
                mul(color, rgb(sphere))
            }
            (Some(sphere), Additive) => add(color, rgb(sphere)),
            // 原典にない方法。
            (Some(sphere), Translucent) => zip(color, rgb(sphere), |a, b| lerp(a, b, sphere[3])),
            (_, None) | (Option::None, _) => color,
        };
        [r, g, b, alpha]
    }
}

/// 4段階の、標準のグラデーション。
fn steps(position: f64) -> [f64; 4] {
    let value = floats([(position * 4.0).min(3.0).floor() as u8 * 85; 4])[0];
    [value, value, value, 1.0]
}

/// 端の画素の中心から外を、端の色にしたグラデーションの値。
fn gradation(position: f64) -> [f64; 4] {
    let value = ((position * 256.0 - 0.5) / 255.0).clamp(0.0, 1.0);
    [value, value, value, 1.0]
}

fn white(_: f64) -> [f64; 4] {
    [1.0; 4]
}

/// 横の位置ごとに違う色のグラデーション。
const GRAD: [Rgba; 8] = [
    [250, 130, 90, 255],
    [40, 220, 130, 255],
    [180, 60, 240, 255],
    [110, 200, 70, 255],
    [230, 90, 160, 255],
    [70, 150, 210, 255],
    [160, 240, 50, 255],
    [255, 255, 255, 255],
];

/// 帯ごとに色とアルファが違う画像。
const GRAPH: [Rgba; 8] = [
    [255, 255, 255, 255],
    [200, 100, 50, 255],
    [50, 200, 100, 128],
    [100, 50, 200, 64],
    [0, 0, 0, 255],
    [255, 0, 255, 200],
    [10, 250, 120, 30],
    [180, 180, 60, 255],
];
/// `GRAPH`に重ねる画像。
const SUB: [Rgba; 8] = [
    [250, 10, 90, 100],
    [30, 160, 240, 255],
    [255, 255, 255, 10],
    [128, 128, 128, 128],
    [70, 90, 110, 200],
    [0, 255, 0, 50],
    [200, 0, 40, 255],
    [60, 120, 180, 77],
];

fn with_type(mut material: Material, material_type: MaterialType) -> Material {
    material.toon.material_type = material_type;
    material
}

#[test]
fn ディフューズマップを2枚重ねる() {
    let _lock = common::lock();
    let dx = init();
    Lights::DEFAULT.set(&dx);
    use LayerBlendType::*;
    for blend_type in [Translucent, Additive, Modulate, Modulate2] {
        for (graph_data, sub_data) in [
            (ColorData::ARGB8, ColorData::ARGB8),
            (ColorData::XRGB8, ColorData::ARGB8),
            (ColorData::ARGB8, ColorData::XRGB8),
        ] {
            let mut material = overwrite();
            material.diffuse_layers = vec![
                layer(0),
                MaterialLayer {
                    texture: Some(1),
                    blend_type,
                },
            ];
            let images: [(&str, ColorData, &[Rgba]); 2] =
                [("a", graph_data, &GRAPH), ("b", sub_data, &SUB)];
            let model = model(&dx, material.clone(), &images);
            let opaque = |color: Rgba, data| {
                let mut color = floats(color);
                if data == ColorData::XRGB8 {
                    color[3] = 1.0;
                }
                color
            };
            // 2枚目は、左右が逆の2組目の座標で読む。
            let merged = |band: usize| {
                let base = opaque(GRAPH[band], graph_data);
                let sub = opaque(SUB[7 - band], sub_data);
                match blend_type {
                    Translucent => std::array::from_fn(|i| lerp(base[i], sub[i], sub[3])),
                    _ => {
                        let [r, g, b] = zip(rgb(base), rgb(sub), |a, b| match blend_type {
                            Additive => a + b,
                            Modulate => a * b,
                            _ => a * b * 2.0,
                        });
                        [r, g, b, base[3]]
                    }
                }
            };
            let label = format!("{blend_type:?} {graph_data:?} {sub_data:?}");
            let lit = |band| {
                let reference = Reference {
                    material: &material,
                    lights: Lights::DEFAULT,
                    graph: merged(band),
                    specular_map: None,
                };
                reference.normal()
            };
            // 頂点ごとにライトを計算する設定でも、同じになる。
            for use_pixel_lighting in [false, true] {
                dx.set_use_pixel_lighting(use_pixel_lighting);
                assert_bands(&render(&dx, &model), lit, &label);
            }
            dx.set_use_pixel_lighting(false);
            dx.set_use_lighting(false);
            let unlit = |band| {
                let [r, g, b, a] = merged(band);
                let diffuse = floats([200, 150, 100, 230]);
                [
                    r * diffuse[0],
                    g * diffuse[1],
                    b * diffuse[2],
                    a * diffuse[3],
                ]
            };
            assert_bands(&render(&dx, &model), unlit, &format!("{label} ライトなし"));
            dx.set_use_lighting(true);
        }
    }
    dx.end().unwrap();
}

#[test]
fn 一枚目がなくても2枚目を重ねる() {
    let _lock = common::lock();
    let dx = init();
    Lights::DEFAULT.set(&dx);
    let mut material = overwrite();
    material.diffuse_layers = vec![
        MaterialLayer {
            texture: None,
            blend_type: LayerBlendType::Translucent,
        },
        MaterialLayer {
            texture: Some(0),
            blend_type: LayerBlendType::Modulate,
        },
    ];
    let model = model(&dx, material.clone(), &[("a", ColorData::ARGB8, &SUB)]);
    let expected = |band: usize| {
        let [r, g, b, _] = floats(SUB[7 - band]);
        let reference = Reference {
            material: &material,
            lights: Lights::DEFAULT,
            graph: [r, g, b, 1.0],
            specular_map: None,
        };
        reference.normal()
    };
    assert_bands(&render(&dx, &model), expected, "画像なし");
    dx.end().unwrap();
}

#[test]
fn 画像の座標の変換を2枚目にも使う() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(false);
    let mut material = overwrite();
    material.diffuse = color_f(WHITE);
    material.diffuse_layers = vec![
        layer(0),
        MaterialLayer {
            texture: Some(1),
            blend_type: LayerBlendType::Modulate,
        },
    ];
    let model = model(
        &dx,
        material,
        &[
            ("a", ColorData::XRGB8, &GRAPH),
            ("b", ColorData::XRGB8, &SUB),
        ],
    );
    for index in 0..2 {
        let wrap = TextureAddressMode::Wrap;
        dx.set_model_texture_address_mode(&model, index, wrap, wrap)
            .unwrap();
    }
    // 2画素分、右を読む。
    dx.set_model_frame_texture_address_transform(
        &model,
        0,
        Float2::new(0.25, 0.0),
        Float2::new(1.0, 1.0),
        Float2::new(0.0, 0.0),
        0.0,
    )
    .unwrap();
    let expected = |band: usize| {
        let (base, sub) = (GRAPH[(band + 2) % 8], SUB[(7 - band + 2) % 8]);
        let [r, g, b] = mul(rgb(floats(base)), rgb(floats(sub)));
        [r, g, b, 1.0]
    };
    assert_bands(&render(&dx, &model), expected, "座標の変換");
    dx.end().unwrap();
}

#[test]
fn スペキュラマップを使う() {
    let _lock = common::lock();
    let dx = init();
    Lights::DEFAULT.set(&dx);
    let mut material = overwrite();
    material.specular_layers = vec![layer(0)];
    for color_data in [ColorData::ARGB8, ColorData::XRGB8] {
        let model = model(&dx, material.clone(), &[("a", color_data, &SUB)]);
        let expected = |band: usize| {
            let reference = Reference {
                material: &material,
                lights: Lights::DEFAULT,
                graph: [1.0; 4],
                specular_map: Some(floats(SUB[band])),
            };
            reference.normal()
        };
        assert_bands(&render(&dx, &model), expected, "スペキュラマップ");
        // 頂点の色を使うなら、材質の色が0でも使う。頂点の色は、読み込んだときの材質の色。
        dx.set_model_use_vertex_specular_color(&model, true)
            .unwrap();
        dx.set_model_material_specular_color(&model, 0, color_f([0; 4]))
            .unwrap();
        assert_bands(&render(&dx, &model), expected, "頂点の色");
        dx.set_model_material_specular_color(&model, 0, material.specular)
            .unwrap();
        dx.set_model_use_vertex_specular_color(&model, false)
            .unwrap();
        // 倍率を掛けた後の色が0なら、使わない。
        dx.set_model_specular_color_scale(&model, ColorF::new(0.0, 0.0, 0.0, 0.0))
            .unwrap();
        let mut dull = material.clone();
        dull.specular = color_f([0; 4]);
        let expected = |_| {
            let reference = Reference {
                material: &dull,
                lights: Lights::DEFAULT,
                graph: [1.0; 4],
                specular_map: None,
            };
            reference.normal()
        };
        assert_bands(&render(&dx, &model), expected, "鏡面反射光なし");
    }
    dx.end().unwrap();
}

/// 頂点の数を変えずに、影響するボーンの数だけが違うメッシュ。どのボーンの行列も、フレームの行列と同じになる。
fn with_bones(mut mesh: SourceMesh, num: usize) -> SourceMesh {
    mesh.bones = vec![bone(0, Matrix::IDENTITY); num];
    let weights: Vec<_> = (0..num).map(|bone| (bone, 1.0 / num as f32)).collect();
    let vertices = vec![&weights[..]; mesh.positions.len()];
    set_weights(&mut mesh, &vertices);
    mesh
}

/// 法線マップの画素。`x`はU座標、`y`はV座標が増える向き、`z`は面の法線の向き。
fn normal_pixel(normal: [f64; 3]) -> Rgba {
    let [r, g, b] = normal.map(|value| ((value + 1.0) * 127.5).round() as u8);
    [r, g, b, 255]
}

#[test]
fn 法線マップで面の向きを変える() {
    let _lock = common::lock();
    let dx = init();
    let normals = [
        [0.0, 0.0, 1.0],
        [0.6, 0.0, 0.8],
        [-0.6, 0.0, 0.8],
        [0.0, 0.6, 0.8],
        [0.0, -0.6, 0.8],
        [0.48, 0.64, 0.6],
        [-0.8, 0.0, 0.6],
        [0.0, 0.8, 0.6],
    ];
    let pixels = normals.map(normal_pixel);
    let light = v(0.48, 0.36, 0.8);
    dx.set_light_direction(light).unwrap();
    let half = {
        let to_light = v(-light.x, -light.y, -light.z);
        (to_light + v(0.0, 0.0, -1.0)).normalize().unwrap()
    };
    Lights::DEFAULT.set(&dx);
    // モデルを置く行列と、そのときのU座標、V座標が増える向き。画面では、Yは上が正。
    let turn = |angle| MatrixD::translation(v(0.0, 0.0, -50.0)) * MatrixD::rotation_z(angle);
    let back = MatrixD::translation(v(0.0, 0.0, 50.0));
    let quarter = std::f64::consts::FRAC_PI_2;
    for num in [0, 2, 6, 9] {
        for (sets_later, has_tangents) in [(false, true), (false, false), (true, false)] {
            let mut material = overwrite();
            material.normal_layers = vec![layer(0)];
            if sets_later {
                // 読み込んだ後に、法線マップを使うようにする。
                material.normal_layers.clear();
            }
            let source = SourceModel {
                textures: vec![texture("a")],
                ..source(vec![with_bones(bands(), num)], vec![material.clone()])
            };
            let images: [(&str, ColorData, u32, &[Rgba]); 1] =
                [("a", ColorData::XRGB8, 8, &pixels)];
            let model = if has_tangents {
                load_with_images(&dx, source, &images)
            } else {
                load_without_tangents(&dx, source, &images)
            };
            if sets_later {
                // 接線を作る前に、接線を使わない材質の画像を描いておく。
                dx.set_model_material_specular_map_texture(&model, 0, Some(0))
                    .unwrap();
                render(&dx, &model);
                dx.set_model_material_specular_map_texture(&model, 0, None)
                    .unwrap();
                dx.set_model_material_normal_map_texture(&model, 0, Some(0))
                    .unwrap();
            }
            for (angle, u, v_axis) in [
                (0.0, v(1.0, 0.0, 0.0), v(0.0, -1.0, 0.0)),
                (2.0 * quarter, v(-1.0, 0.0, 0.0), v(0.0, 1.0, 0.0)),
            ] {
                // 軸ごとに違う拡大率でも、面に沿う向きは変わらない。
                let scaling = MatrixD::scaling(v(1.0, 1.0, 3.0));
                let matrix = turn(angle) * scaling * back;
                dx.set_model_matrix(&model, Some(matrix)).unwrap();
                let expected = |band: usize| {
                    let band = if angle == 0.0 { band } else { 7 - band };
                    let [x, y, z, _] = pixels[band];
                    let [x, y, z] = [x, y, z].map(|value| f64::from(value) / 127.5 - 1.0);
                    let normal = (u * x + v_axis * y + v(0.0, 0.0, -1.0) * z)
                        .normalize()
                        .unwrap();
                    let reference = Reference {
                        material: &material,
                        lights: Lights {
                            angle: (-normal.dot(light)).max(0.0),
                            half: normal.dot(half).max(0.0),
                            ..Lights::DEFAULT
                        },
                        graph: [1.0; 4],
                        specular_map: None,
                    };
                    reference.normal()
                };
                let label = format!("{num} {sets_later} {has_tangents} {angle}");
                assert_bands(&render(&dx, &model), expected, &label);
            }
            // 法線マップを取り除くと、頂点の法線に戻る。
            dx.set_model_matrix(&model, None).unwrap();
            dx.set_model_material_normal_map_texture(&model, 0, None)
                .unwrap();
            let expected = |_| {
                let reference = Reference {
                    material: &material,
                    lights: Lights {
                        angle: light.z,
                        half: -half.z,
                        ..Lights::DEFAULT
                    },
                    graph: [1.0; 4],
                    specular_map: None,
                };
                reference.normal()
            };
            assert_bands(&render(&dx, &model), expected, "法線マップなし");
        }
    }
    dx.end().unwrap();
}

#[test]
fn 法線マップの向きを出力する() {
    let _lock = common::lock();
    let dx = init();
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            alpha_channel: true,
            channel_format: ChannelFormat::new(4, ChannelType::F32).unwrap(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let target = dx.make_graph_with_options(WIDTH, HEIGHT, &options).unwrap();
    dx.set_draw_screen(&target).unwrap();
    set_ortho_camera(&dx);
    dx.set_model_draw_mode(ModelDrawMode::NormalDepth);
    let pixels = GRAPH.map(|[r, g, _, _]| [r, g, 255, 255]);
    for material_type in [
        MaterialType::Normal,
        MaterialType::Toon,
        MaterialType::Toon2,
    ] {
        let mut material = with_type(overwrite(), material_type);
        material.normal_layers = vec![layer(0)];
        let model = model(&dx, material, &[("a", ColorData::XRGB8, &pixels)]);
        clear(&dx, [0; 4]);
        dx.draw_model(&model).unwrap();
        let image = read_back_graph_surface(&dx, &target, 0, 0).unwrap();
        for (band, pixel) in pixels.iter().enumerate() {
            let [x, y, z, _] = pixel.map(|value| f64::from(value) / 127.5 - 1.0);
            // 画面の右がU、下がV、手前が法線の向き。
            let normal = v(x, -y, -z).normalize().unwrap();
            let expected = [normal.x, normal.y, normal.z].map(|value| value * 0.5 + 0.5);
            let color = image.get_pixel_f(band as i32 * 8 + 3, 20).unwrap();
            for (actual, expected) in [color.r, color.g, color.b].into_iter().zip(expected) {
                assert!(
                    (f64::from(actual) - expected).abs() < 1e-5,
                    "{material_type:?} {band}: {color:?} {expected}"
                );
            }
        }
    }
    dx.set_model_draw_mode(ModelDrawMode::Normal);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    dx.end().unwrap();
}

/// `lights`の光の強さを`rate`倍にしたもの。
fn scaled(lights: Lights, rate: f64) -> Lights {
    let scale = |color: [f64; 3]| color.map(|value| value * rate);
    Lights {
        diffuse: scale(lights.diffuse),
        ambient: scale(lights.ambient),
        specular: scale(lights.specular),
        ..lights
    }
}

const BLEND_TYPES: [MaterialBlendType; 4] = [
    MaterialBlendType::Translucent,
    MaterialBlendType::Additive,
    MaterialBlendType::Modulate,
    MaterialBlendType::None,
];

/// 8画素の画像を、補間せずに読む。
fn nearest(pixels: [Rgba; 8]) -> impl Fn(f64) -> [f64; 4] {
    move |position| floats(pixels[((position * 8.0) as usize).min(7)])
}

#[test]
fn トゥーンレンダリングで描く() {
    let _lock = common::lock();
    let dx = init();
    for diffuse_blend in BLEND_TYPES {
        for specular_blend in BLEND_TYPES {
            let mut material = with_type(overwrite(), MaterialType::Toon);
            material.diffuse_layers = vec![layer(0)];
            material.toon.diffuse_grad_blend_type = diffuse_blend;
            material.toon.specular_grad_blend_type = specular_blend;
            material.toon.diffuse_grad_texture = GradTexture::Texture(1);
            material.toon.specular_grad_texture = GradTexture::Texture(2);
            let images: [(&str, ColorData, &[Rgba]); 3] = [
                ("a", ColorData::ARGB8, &GRAPH),
                ("b", ColorData::ARGB8, &SUB),
                ("c", ColorData::ARGB8, &GRAPH),
            ];
            let toon = model(&dx, material.clone(), &images);
            for rate in [0.3, 0.7, 1.0, 1.6] {
                let lights = scaled(Lights::DEFAULT, rate);
                lights.set(&dx);
                let expected = |band: usize| {
                    let reference = Reference {
                        material: &material,
                        lights,
                        graph: floats(GRAPH[band]),
                        specular_map: None,
                    };
                    reference.toon(nearest(SUB), nearest(GRAPH))
                };
                let label = format!("{diffuse_blend:?} {specular_blend:?} {rate}");
                assert_bands(&render(&dx, &toon), expected, &label);
            }
        }
    }
    // 鏡面反射光の色がなければ、グラデーションの画像も重ねない。
    let mut material = with_type(overwrite(), MaterialType::Toon);
    material.specular = color_f([0; 4]);
    material.toon.specular_grad_blend_type = MaterialBlendType::Translucent;
    material.toon.specular_grad_texture = GradTexture::Texture(0);
    let toon = model(&dx, material.clone(), &[("a", ColorData::ARGB8, &GRAPH)]);
    material.toon.specular_grad_blend_type = MaterialBlendType::None;
    Lights::DEFAULT.set(&dx);
    let expected = |_| {
        let reference = Reference {
            material: &material,
            lights: Lights::DEFAULT,
            graph: [1.0; 4],
            specular_map: None,
        };
        reference.toon(steps, white)
    };
    assert_bands(&render(&dx, &toon), expected, "鏡面反射光の色がない");
    dx.end().unwrap();
}

#[test]
fn トゥーンレンダリングの既定の画像を使う() {
    let _lock = common::lock();
    let dx = init();
    type Grad = fn(f64) -> [f64; 4];
    let grads: [(GradTexture, Grad); 2] = [
        (GradTexture::Default, steps),
        (GradTexture::Gradation, gradation),
    ];
    for (diffuse, diffuse_grad) in grads {
        for (specular, specular_grad) in grads {
            let mut material = with_type(overwrite(), MaterialType::Toon);
            material.toon.diffuse_grad_texture = diffuse;
            material.toon.specular_grad_texture = specular;
            let model = model(&dx, material.clone(), &[]);
            // 4段階のすべてを通る。
            for rate in [0.1, 0.35, 0.65, 0.9, 2.0] {
                let lights = scaled(Lights::DEFAULT, rate);
                lights.set(&dx);
                let expected = |_| {
                    let reference = Reference {
                        material: &material,
                        lights,
                        graph: [1.0; 4],
                        specular_map: None,
                    };
                    reference.toon(diffuse_grad, specular_grad)
                };
                let label = format!("{diffuse:?} {specular:?} {rate}");
                assert_bands(&render(&dx, &model), expected, &label);
            }
        }
    }
    dx.end().unwrap();
}

#[test]
fn グラデーションの端の色を反対の端と混ぜない() {
    let _lock = common::lock();
    let dx = init();
    let mut material = with_type(overwrite(), MaterialType::Toon);
    material.toon.diffuse_grad_texture = GradTexture::Texture(0);
    let (dark, bright) = ([10, 20, 30, 255], [240, 230, 220, 255]);
    let model = model(
        &dx,
        material.clone(),
        &[("a", ColorData::XRGB8, &[dark, bright])],
    );
    // 繰り返して補間する設定でも、範囲の外は使わない。
    let wrap = TextureAddressMode::Wrap;
    dx.set_model_texture_address_mode(&model, 0, wrap, wrap)
        .unwrap();
    dx.set_model_texture_sample_filter_mode(&model, 0, DrawMode::Bilinear)
        .unwrap();
    for (rate, color) in [(0.0, dark), (3.0, bright)] {
        let lights = Lights {
            global_ambient: [0.0; 3],
            ..scaled(Lights::DEFAULT, rate)
        };
        let mut material = material.clone();
        material.emissive = color_f([0; 4]);
        dx.set_model_material_emissive_color(&model, 0, material.emissive)
            .unwrap();
        lights.set(&dx);
        let expected = |_| {
            // 光がなければ、色の元になる明るさは白とみなす。
            let light = if rate == 0.0 {
                [1.0; 3]
            } else {
                let [r, g, b] = lights.diffuse.map(|value| (value * 0.8).min(1.0));
                let max = r.max(g).max(b);
                [r / max, g / max, b / max]
            };
            let diffuse = rgb(floats([200, 150, 100, 230]));
            let base = mul(mul(light, diffuse), rgb(floats(color)));
            let reference = Reference {
                material: &material,
                lights,
                graph: [1.0; 4],
                specular_map: None,
            };
            let total = reference.specular();
            let shine = if rate == 0.0 {
                [0.0; 3]
            } else {
                let vivid = saturate(total).map(|value| value / largest(saturate(total)));
                mul(vivid, rgb(floats([90, 120, 160, 0])))
            };
            let shine = shine.map(|value| value * steps(largest(total))[0]);
            let [r, g, b] = add(base, shine);
            [r, g, b, floats([230; 4])[0]]
        };
        assert_bands(&render(&dx, &model), expected, &format!("{rate}"));
    }
    // 鏡面反射光のグラデーションも、同じように読む。
    let mut material = with_type(overwrite(), MaterialType::Toon);
    material.power = 1.0;
    material.toon.specular_grad_texture = GradTexture::Texture(0);
    let model = self::model(
        &dx,
        material.clone(),
        &[("a", ColorData::XRGB8, &[dark, bright])],
    );
    dx.set_model_texture_address_mode(&model, 0, wrap, wrap)
        .unwrap();
    dx.set_model_texture_sample_filter_mode(&model, 0, DrawMode::Bilinear)
        .unwrap();
    // 拡散光と鏡面反射光の、最も大きい成分が1を超える。
    let lights = scaled(Lights::DEFAULT, 3.0);
    lights.set(&dx);
    let expected = |_| {
        let reference = Reference {
            material: &material,
            lights,
            graph: [1.0; 4],
            specular_map: None,
        };
        reference.toon(steps, |_| floats(bright))
    };
    assert_bands(&render(&dx, &model), expected, "鏡面反射光");
    dx.end().unwrap();
}

#[test]
fn トゥーンレンダリングでスペキュラマップと法線マップを使う() {
    let _lock = common::lock();
    let dx = init();
    let normal = [0.6, 0.0, 0.8];
    let pixel = normal_pixel(normal);
    let [x, y, z, _] = pixel.map(|value| f64::from(value) / 127.5 - 1.0);
    let normal = v(x, -y, -z).normalize().unwrap();
    let half = (v(-0.6, 0.0, -0.8) + v(0.0, 0.0, -1.0))
        .normalize()
        .unwrap();
    // 光の進む向きを左右逆にして、法線マップの向きに当てる。
    dx.set_light_direction(v(-0.6, 0.0, 0.8)).unwrap();
    let half = v(-half.x, half.y, half.z);
    let lights = Lights {
        angle: -normal.dot(v(-0.6, 0.0, 0.8)),
        half: normal.dot(half),
        ..scaled(Lights::DEFAULT, 0.7)
    };
    lights.set(&dx);
    for material_type in [MaterialType::Toon, MaterialType::Toon2] {
        for blend_type in BLEND_TYPES {
            let mut material = with_type(overwrite(), material_type);
            material.specular_layers = vec![layer(0)];
            material.normal_layers = vec![layer(1)];
            // 2枚目のディフューズマップは使わない。
            material.diffuse_layers = vec![layer(2), layer(0)];
            material.toon.diffuse_grad_texture = GradTexture::Gradation;
            material.toon.specular_grad_blend_type = blend_type;
            let images: [(&str, ColorData, &[Rgba]); 3] = [
                ("a", ColorData::ARGB8, &SUB),
                ("b", ColorData::XRGB8, &[pixel; 8]),
                ("c", ColorData::ARGB8, &GRAPH),
            ];
            let model = model(&dx, material.clone(), &images);
            let expected = |band: usize| {
                let reference = Reference {
                    material: &material,
                    lights,
                    graph: floats(GRAPH[band]),
                    specular_map: Some(floats(SUB[band])),
                };
                match material_type {
                    MaterialType::Toon => reference.toon(gradation, steps),
                    _ => reference.toon2(white, None),
                }
            };
            let label = format!("{material_type:?} {blend_type:?}");
            assert_bands(&render(&dx, &model), expected, &label);
        }
    }
    dx.end().unwrap();
}

#[test]
fn mmd互換のトゥーンレンダリングで描く() {
    let _lock = common::lock();
    let dx = init();
    // 法線が傾いた面。スフィアマップの座標は、(x / 2 + 0.5, -y / 2 + 0.5)。
    let normal = v(0.36, 0.48, -0.8);
    let light = v(0.0, 0.0, 1.0);
    dx.set_light_direction(light).unwrap();
    let half = v(0.0, 0.0, -1.0);
    let mut sphere: Vec<Rgba> = vec![[1, 2, 3, 4]; 16];
    let sphere_color = [100, 200, 50, 150];
    // (0.68, 0.26)は、4×4の画像の左から3番目、上から2番目の画素。
    sphere[4 + 2] = sphere_color;
    let grad: Vec<Rgba> = vec![[250, 200, 100, 9], [100, 220, 240, 99]];
    let grad_at = |position: f64| floats(grad[((position * 2.0) as usize).min(1)]);
    for sphere_blend in BLEND_TYPES {
        for has_grad in [false, true] {
            for has_sphere in [false, true] {
                let mut material = with_type(overwrite(), MaterialType::Toon2);
                material.diffuse_layers = vec![layer(0)];
                material.toon.sphere_map_texture = has_sphere.then_some(1);
                material.toon.sphere_map_blend_type = sphere_blend;
                // 合成の方法は、グラデーションには使わない。
                material.toon.diffuse_grad_blend_type = MaterialBlendType::None;
                if has_grad {
                    material.toon.diffuse_grad_texture = GradTexture::Texture(2);
                }
                let mut mesh = bands();
                mesh.normals = vec![f(normal)];
                let source = SourceModel {
                    textures: ["a", "b", "c"].map(texture).to_vec(),
                    ..source(vec![mesh], vec![material.clone()])
                };
                let images: [(&str, ColorData, u32, &[Rgba]); 3] = [
                    ("a", ColorData::ARGB8, 8, &GRAPH),
                    ("b", ColorData::ARGB8, 4, &sphere),
                    ("c", ColorData::ARGB8, 2, &grad),
                ];
                let model = load_with_images(&dx, source, &images);
                for (rate, half_lambert) in [(0.5, false), (1.5, false), (0.8, true)] {
                    dx.set_use_half_lambert_lighting(half_lambert);
                    let angle = -normal.dot(light);
                    let lights = Lights {
                        angle: if half_lambert {
                            (angle * 0.5 + 0.5).powi(2)
                        } else {
                            angle
                        },
                        half: normal.dot(half),
                        ..scaled(Lights::DEFAULT, rate)
                    };
                    lights.set(&dx);
                    let expected = |band: usize| {
                        let reference = Reference {
                            material: &material,
                            lights,
                            graph: floats(GRAPH[band]),
                            specular_map: None,
                        };
                        let sphere = has_sphere.then_some(floats(sphere_color));
                        if has_grad {
                            reference.toon2(grad_at, sphere)
                        } else {
                            reference.toon2(white, sphere)
                        }
                    };
                    let label = format!("{sphere_blend:?} {has_grad} {has_sphere} {rate}");
                    assert_bands(&render(&dx, &model), expected, &label);
                }
            }
        }
    }
    dx.end().unwrap();
}

#[test]
fn トゥーンレンダリングで複数のライトを足す() {
    let _lock = common::lock();
    let dx = init();
    // 角度は、2つのライトの0.4ずつを足した0.8になる。
    let direction = v(0.0, 21.0_f64.sqrt() / 5.0, 0.4);
    let second = dx.create_dir_light_handle(direction).unwrap();
    dx.set_light_direction(direction).unwrap();
    let half = scaled(Lights::DEFAULT, 0.5);
    let color = |[r, g, b]: [f64; 3]| ColorF::new(r as f32, g as f32, b as f32, 1.0);
    dx.set_light_dif_color_handle(&second, color(half.diffuse))
        .unwrap();
    dx.set_light_amb_color_handle(&second, color(half.ambient))
        .unwrap();
    half.set(&dx);
    for material_type in [MaterialType::Toon, MaterialType::Toon2] {
        let mut material = with_type(overwrite(), material_type);
        material.specular = color_f([0; 4]);
        material.toon.diffuse_grad_texture = GradTexture::Texture(0);
        let model = model(&dx, material.clone(), &[("a", ColorData::XRGB8, &GRAD)]);
        let expected = |_| {
            let reference = |angle| Reference {
                material: &material,
                lights: Lights {
                    angle,
                    global_ambient: half.global_ambient,
                    ..Lights::DEFAULT
                },
                graph: [1.0; 4],
                specular_map: None,
            };
            match material_type {
                // 半分の明るさのライトが2つあるので、合わせて1つ分になる。
                MaterialType::Toon => reference(0.4).toon(nearest(GRAD), white),
                _ => reference(0.8).toon2(nearest(GRAD), None),
            }
        };
        assert_bands(
            &render(&dx, &model),
            expected,
            &format!("{material_type:?}"),
        );
    }
    dx.end().unwrap();
}

#[test]
fn トゥーンレンダリングの影と距離による減衰() {
    let _lock = common::lock();
    let dx = init();
    // 光がすべて届かないなら、角度によらない光も弱まる。
    let atten = dxrust::LightRangeAtten {
        range: 1000.0,
        atten0: 2.5,
        atten1: 0.0,
        atten2: 0.0,
    };
    for material_type in [MaterialType::Toon, MaterialType::Toon2] {
        let mut material = with_type(overwrite(), material_type);
        // `Toon2`では、標準の画像は、どこでも白になる。
        material.toon.diffuse_grad_texture = match material_type {
            MaterialType::Toon => GradTexture::Gradation,
            _ => GradTexture::Texture(0),
        };
        material.specular = color_f([0; 4]);
        let model = model(&dx, material.clone(), &[("a", ColorData::XRGB8, &GRAD)]);
        // 遠くにある点光源は、画面のどこでも、同じ向きから当たる。
        dx.change_light_type_point(
            v(0.0, 0.0, -500_000.0),
            dxrust::LightRangeAtten {
                range: 1e7,
                ..atten
            },
        )
        .unwrap();
        Lights::DEFAULT.set(&dx);
        let lights = Lights {
            angle: 1.0,
            ..scaled(Lights::DEFAULT, 0.4)
        };
        let check = |lights: Lights, label: &str| {
            let expected = |_| {
                let reference = Reference {
                    material: &material,
                    lights,
                    graph: [1.0; 4],
                    specular_map: None,
                };
                match material_type {
                    MaterialType::Toon => reference.toon(gradation, white),
                    // グラデーションの位置にも、減衰が掛かる。
                    _ => reference.toon2(|_| nearest(GRAD)(0.4), None),
                }
            };
            assert_bands(&render(&dx, &model), expected, label);
        };
        check(lights, &format!("減衰 {material_type:?}"));

        // 面の手前の物の影に入ると、拡散光と鏡面反射光がなくなる。
        let light = v(0.0, 0.0, 1.0);
        dx.change_light_type_dir(light).unwrap();
        let (w, h) = (f64::from(WIDTH), f64::from(HEIGHT));
        let cover = [
            (-9.0, -9.0),
            (w + 9.0, -9.0),
            (w + 9.0, h + 9.0),
            (-9.0, h + 9.0),
        ];
        let cover = cover.map(|(x, y)| ortho(x, y, 20.0));
        let cover = load(
            &dx,
            source(vec![polygon(0, &cover)], vec![Material::default()]),
        );
        let map = dx.make_shadow_map(64, 64).unwrap();
        dx.set_shadow_map_light_direction(&map, light).unwrap();
        dx.set_shadow_map_draw_area(&map, v(-40.0, -40.0, 0.0), v(40.0, 40.0, 100.0))
            .unwrap();
        dx.shadow_map_draw(&map, || dx.draw_model(&cover)).unwrap();
        dx.set_use_shadow_map(0, Some(&map)).unwrap();
        let image = render(&dx, &model);
        dx.set_use_shadow_map(0, None).unwrap();
        let reference = Reference {
            material: &material,
            lights: Lights {
                angle: 0.0,
                ..Lights::DEFAULT
            },
            graph: [1.0; 4],
            specular_map: None,
        };
        let diffuse = rgb(floats([200, 150, 100, 230]));
        let [r, g, b] = match material_type {
            // 光がない所の色の元になる明るさは、白とみなす。
            MaterialType::Toon => {
                let grad = gradation(largest(reference.ambient()));
                mul(diffuse, rgb(grad))
            }
            _ => {
                let light = add(mul(diffuse, Lights::DEFAULT.diffuse), reference.ambient());
                mul(saturate(light), rgb(floats(GRAD[0])))
            }
        };
        assert_bands(&image, |_| [r, g, b, floats([230; 4])[0]], "影");
    }
    dx.end().unwrap();
}

#[test]
fn 読めなかった画像を使わない() {
    let _lock = common::lock();
    let dx = init();
    Lights::DEFAULT.set(&dx);
    let base = with_type(overwrite(), MaterialType::Toon2);
    let mut broken = base.clone();
    broken.normal_layers = vec![layer(0)];
    broken.toon.sphere_map_texture = Some(0);
    let textured = |material| {
        let source = SourceModel {
            textures: vec![texture("ない")],
            ..source(vec![bands()], vec![material])
        };
        load_with_images(&dx, source, &[])
    };
    let expected = render(&dx, &textured(base));
    for blend_type in BLEND_TYPES {
        broken.toon.sphere_map_blend_type = blend_type;
        let model = textured(broken.clone());
        assert_eq!(
            render(&dx, &model).pixels,
            expected.pixels,
            "{blend_type:?}"
        );
        // 読める画像に差し替えると、使う。
        let red = opaque_graph(&dx, 1, &[[255, 10, 20, 255]]);
        dx.set_model_texture_graph(&model, 0, &red, false).unwrap();
        assert_ne!(render(&dx, &model).pixels, expected.pixels);
    }
    dx.end().unwrap();
}

#[test]
fn 材質の値を描く() {
    let _lock = common::lock();
    let dx = init();
    use ModelMaterialType::*;
    let (min, max) = (0.2, 0.6);
    // 輝度は0.299、0.587、0.114の重みの和。
    let specular = |value: f32| ColorF::new(value, value, value, 0.3);
    let model = model(
        &dx,
        Material {
            diffuse_layers: vec![layer(0)],
            ..overwrite()
        },
        &[("a", ColorData::ARGB8, &GRAPH)],
    );
    // どれも、結果に影響しない。
    dx.set_model_material_draw_add_color(&model, 0, 50, 60, 70)
        .unwrap();
    dx.set_model_opacity_rate(&model, 0.5).unwrap();
    dx.set_model_use_vertex_diffuse_color(&model, true).unwrap();
    dx.set_model_use_vertex_specular_color(&model, true)
        .unwrap();
    dx.set_fog_enable(true);
    dx.set_fog_color(255, 0, 0);
    dx.set_fog_mode(FogMode::Linear);
    dx.set_fog_start_end(0.0, 60.0).unwrap();
    let check = |material_type, expected: f64, label: &str| {
        dx.set_model_material_type(&model, 0, material_type)
            .unwrap();
        let expected = |band: usize| {
            let alpha = floats(GRAPH[band])[3];
            [expected, expected, expected, alpha]
        };
        assert_bands(&render(&dx, &model), expected, label);
    };
    for (value, unorm) in [
        (0.0, 0.0),
        (0.2, 0.0),
        (0.3, 0.25),
        (0.5, 0.75),
        (0.6, 1.0),
        (0.9, 1.0),
    ] {
        dx.set_model_material_specular_color(&model, 0, specular(value))
            .unwrap();
        dx.set_model_material_specular_power(&model, 0, 0.0)
            .unwrap();
        let label = |name: &str| format!("{name} {value}");
        check(MatSpecLuminanceUnorm { min, max }, unorm, &label("輝度"));
        check(
            MatSpecLuminanceClipUnorm {
                min,
                max,
                clip: 0.4,
            },
            if value >= 0.4 { unorm } else { 0.0 },
            &label("輝度の下限"),
        );
        check(
            MatSpecLuminanceCmpGreaterEqual { cmp: 0.4 },
            if value >= 0.4 { 1.0 } else { 0.0 },
            &label("輝度の比較"),
        );
        // 逆向きの範囲では、明るさが逆になる。
        check(
            MatSpecLuminanceUnorm { min: max, max: min },
            1.0 - unorm,
            &label("逆向き"),
        );
        // 鏡面反射光の色ではなく、鋭さを使う。
        dx.set_model_material_specular_color(&model, 0, specular(0.77))
            .unwrap();
        dx.set_model_material_specular_power(&model, 0, value)
            .unwrap();
        check(MatSpecPowerUnorm { min, max }, unorm, &label("鋭さ"));
        check(
            MatSpecPowerClipUnorm {
                min,
                max,
                clip: 0.5,
            },
            if value >= 0.5 { unorm } else { 0.0 },
            &label("鋭さの下限"),
        );
        // ちょうど等しい値は、大きい側に入る。
        check(
            MatSpecPowerCmpGreaterEqual { cmp: 0.5 },
            if value >= 0.5 { 1.0 } else { 0.0 },
            &label("鋭さの比較"),
        );
        // 幅のない範囲。
        check(
            MatSpecPowerUnorm { min: 0.5, max: 0.5 },
            if value >= 0.5 { 1.0 } else { 0.0 },
            &label("幅なし"),
        );
    }
    // 輝度は、色ごとの重みを付けて足す。モデルの倍率も掛ける。
    for (color, luminance) in [
        (ColorF::new(1.0, 0.0, 0.0, 0.0), 0.299),
        (ColorF::new(0.0, 1.0, 0.0, 0.0), 0.587),
        (ColorF::new(0.0, 0.0, 1.0, 0.0), 0.114),
    ] {
        dx.set_model_material_specular_color(&model, 0, color)
            .unwrap();
        check(
            MatSpecLuminanceUnorm { min: 0.0, max: 1.0 },
            luminance,
            "重み",
        );
        dx.set_model_specular_color_scale(&model, ColorF::new(0.5, 0.5, 0.5, 1.0))
            .unwrap();
        check(
            MatSpecLuminanceUnorm { min: 0.0, max: 1.0 },
            luminance / 2.0,
            "倍率",
        );
        dx.set_model_specular_color_scale(&model, ColorF::new(1.0, 1.0, 1.0, 1.0))
            .unwrap();
    }
    // 色にアルファを掛ける設定では、アルファブレンドと同じ結果になる。
    dx.set_model_material_type(&model, 0, MatSpecPowerCmpGreaterEqual { cmp: 0.0 })
        .unwrap();
    dx.set_model_material_draw_blend_mode(&model, 0, BlendMode::Alpha, 255)
        .unwrap();
    let plain = render(&dx, &model);
    dx.set_model_use_draw_mul_alpha_color(&model, true).unwrap();
    let multiplied = render(&dx, &model);
    dx.set_model_use_draw_mul_alpha_color(&model, false)
        .unwrap();
    for x in (0..8).map(|band| band * 8 + 3) {
        let (plain, multiplied) = (plain.pixel(x, 20), multiplied.pixel(x, 20));
        for (plain, multiplied) in plain[..3].iter().zip(&multiplied[..3]) {
            assert!(plain.abs_diff(*multiplied) <= 1, "{plain:?} {multiplied:?}");
        }
    }
    // アルファテストと合成の方法は、普通の材質と同じように働く。
    dx.set_model_material_draw_alpha_test(&model, 0, Some((CmpType::GreaterEqual, 128)))
        .unwrap();
    dx.set_model_material_draw_blend_mode(&model, 0, BlendMode::Alpha, 255)
        .unwrap();
    dx.set_model_material_type(&model, 0, MatSpecPowerCmpGreaterEqual { cmp: 0.0 })
        .unwrap();
    let expected = |band: usize| {
        let alpha = floats(GRAPH[band])[3];
        let back = floats(BACK);
        if GRAPH[band][3] < 128 {
            return back;
        }
        let [r, g, b, _] = back.map(|back| lerp(back, 1.0, alpha));
        [r, g, b, alpha + (1.0 - alpha)]
    };
    let image = render(&dx, &model);
    for band in 0..8 {
        let actual = image.pixel(band * 8 + 3, 20);
        let expected = expected(band as usize).map(|value| value * 255.0);
        for channel in 0..3 {
            let error = f64::from(actual[channel]) - expected[channel];
            assert!(error.abs() <= 1.0, "{band} {actual:?} {expected:?}");
        }
    }
    dx.end().unwrap();
}

#[test]
fn 色を足す() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(false);
    let mut material = overwrite();
    material.diffuse_layers = vec![layer(0)];
    let model = model(&dx, material, &[("a", ColorData::ARGB8, &GRAPH)]);
    let shared = dx.duplicate_model(&model).unwrap();
    dx.set_fog_enable(true);
    dx.set_fog_color(255, 0, 0);
    dx.set_fog_mode(FogMode::Linear);
    // 奥行き50の面では、元の色が3/4残る。
    dx.set_fog_start_end(40.0, 80.0).unwrap();
    let base = |band: usize| {
        let diffuse = floats([200, 150, 100, 230]);
        let graph = floats(GRAPH[band]);
        let color = mul(rgb(graph), rgb(diffuse));
        let [r, g, b] = zip([1.0, 0.0, 0.0], color, |fog, color| lerp(fog, color, 0.75));
        [r, g, b, graph[3] * diffuse[3]]
    };
    for add_color in [(0, 0, 0), (40, -30, 1000), (-1000, 255, 5)] {
        let (red, green, blue) = add_color;
        dx.set_model_material_draw_add_color(&model, 0, red, green, blue)
            .unwrap();
        // 足す色には、フォグを掛けない。
        let expected = |band| {
            let [r, g, b, a] = base(band);
            let add = [red, green, blue].map(|value| f64::from(value) / 255.0);
            [r + add[0], g + add[1], b + add[2], a]
        };
        assert_bands(&render(&dx, &model), expected, &format!("{add_color:?}"));
        assert_bands(&render(&dx, &shared), base, "共有するモデル");
    }
    // ほかの描画には影響しない。
    assert_eq!(dx.draw_add_color(), (0, 0, 0));
    dx.end().unwrap();
}

#[test]
fn 輪郭線にも色を足す() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(false);
    let mut material = overwrite();
    material.toon = MaterialToon {
        material_type: MaterialType::Toon,
        outline_width: 4.0,
        outline_color: color_f([50, 60, 70, 255]),
        ..Default::default()
    };
    // 奥行きのある箱なら、前面の外側に輪郭線が見える。
    let (left, right, top, bottom) = (20.0, 44.0, 14.0, 34.0);
    let corner = |x, y, z| ortho(x, y, z);
    let faces = [
        [
            corner(left, top, 40.0),
            corner(right, top, 40.0),
            corner(right, bottom, 40.0),
            corner(left, bottom, 40.0),
        ],
        [
            corner(right, top, 60.0),
            corner(left, top, 60.0),
            corner(left, bottom, 60.0),
            corner(right, bottom, 60.0),
        ],
    ];
    let meshes: Vec<_> = faces
        .iter()
        .map(|face| {
            let mut mesh = polygon(1, face);
            // 輪郭線は、法線の向きに広がる。
            mesh.normals = face
                .iter()
                .map(|point| f(v(point.x.signum(), point.y.signum(), 0.0)))
                .collect();
            for (index, corner) in mesh.faces[0].corners.iter_mut().enumerate() {
                corner.normal = index;
            }
            mesh
        })
        .collect();
    // 使わない0番の材質には、違う色を設定する。
    let model = load(&dx, source(meshes, vec![material.clone(), material]));
    dx.set_model_material_draw_add_color(&model, 0, 7, 7, 7)
        .unwrap();
    dx.set_model_material_draw_add_color(&model, 1, 100, 0, -20)
        .unwrap();
    let image = render(&dx, &model);
    let near = |x, y, expected: [u8; 3]| {
        let actual = image.pixel(x, y);
        for (actual, expected) in actual.into_iter().zip(expected) {
            assert!(actual.abs_diff(expected) <= 1, "({x}, {y}) {actual:?}");
        }
    };
    near(32, 24, [255, 150, 80]);
    near(18, 24, [150, 60, 50]);
    // 太さを0にすると、輪郭線が消える。
    dx.set_model_material_outline_width(&model, 1, 0.0).unwrap();
    assert_eq!(render(&dx, &model).pixel(18, 24), BACK);
    dx.set_model_material_outline_width(&model, 1, 4.0).unwrap();
    dx.set_model_material_outline_color(&model, 1, color_f([9, 60, 70, 0]))
        .unwrap();
    let pixel = render(&dx, &model).pixel(18, 24);
    assert!(pixel[0].abs_diff(109) <= 1, "{pixel:?}");
    dx.end().unwrap();
}

#[test]
fn アルファを掛けた色に各種の画像を合成する() {
    let _lock = common::lock();
    let dx = init();
    let lights = scaled(Lights::DEFAULT, 0.6);
    lights.set(&dx);
    let mut toon = with_type(overwrite(), MaterialType::Toon);
    toon.toon.diffuse_grad_texture = GradTexture::Texture(1);
    toon.toon.diffuse_grad_blend_type = MaterialBlendType::Additive;
    let mut sphere = with_type(overwrite(), MaterialType::Toon2);
    sphere.toon.sphere_map_texture = Some(1);
    sphere.toon.sphere_map_blend_type = MaterialBlendType::Additive;
    for (mut material, name) in [(overwrite(), "標準"), (toon, "Toon"), (sphere, "Toon2")] {
        material.diffuse_layers = vec![layer(0)];
        material.draw_blend_mode = DrawBlendMode::Alpha;
        // 先に収めるか後に収めるかで変わらないように、1を超えない色にする。
        material.diffuse = color_f([120, 90, 60, 255]);
        material.specular = color_f([40, 50, 60, 0]);
        let color = [60, 70, 80, 255];
        let images: [(&str, ColorData, &[Rgba]); 2] = [
            ("a", ColorData::ARGB8, &GRAPH),
            ("b", ColorData::XRGB8, &[color; 8]),
        ];
        let model = model(&dx, material, &images);
        // アルファブレンドと、アルファを掛けてから加える方法は、同じ結果になる。
        let expected = render(&dx, &model);
        dx.set_model_use_draw_mul_alpha_color(&model, true).unwrap();
        let actual = render(&dx, &model);
        for band in 0..8 {
            let (a, b) = (
                actual.pixel(band * 8 + 3, 9),
                expected.pixel(band * 8 + 3, 9),
            );
            let near = a[..3].iter().zip(&b[..3]).all(|(a, b)| a.abs_diff(*b) <= 1);
            assert!(near, "{name} {band} {a:?} {b:?}");
        }
    }
    dx.end().unwrap();
}

#[test]
fn アルファが掛かった画像に各種の画像を合成する() {
    let _lock = common::lock();
    let dx = init();
    scaled(Lights::DEFAULT, 0.6).set(&dx);
    // フォグと足す色にも、同じアルファを掛ける。
    dx.set_fog_enable(true);
    dx.set_fog_color(90, 40, 10);
    dx.set_fog_mode(FogMode::Linear);
    dx.set_fog_start_end(40.0, 80.0).unwrap();
    // アルファを掛けても、整数になる色。
    let straight: [Rgba; 8] =
        [0, 51, 102, 153, 204, 255, 51, 204].map(|alpha| [200, 100, 50, alpha]);
    let mut sub = [[60, 90, 120, 128]; 8];
    // アルファが0の画素の元の色は分からないが、2枚目が不透明なら、結果には関係しない。2枚目は、左右が逆の座標で読む。
    sub[7][3] = 255;
    let premultiplied = straight.map(|[r, g, b, a]| {
        let multiply = |value: u8| (u32::from(value) * u32::from(a) / 255) as u8;
        [multiply(r), multiply(g), multiply(b), a]
    });
    for material_type in [
        MaterialType::Normal,
        MaterialType::Toon,
        MaterialType::Toon2,
    ] {
        for blend_type in BLEND_TYPES {
            let mut material = with_type(overwrite(), material_type);
            // 1を超えない色にする。
            material.diffuse = color_f([120, 90, 60, 255]);
            material.specular = color_f([40, 50, 60, 0]);
            material.diffuse_layers = vec![layer(0)];
            material.toon.diffuse_grad_texture = GradTexture::Texture(1);
            material.toon.diffuse_grad_blend_type = blend_type;
            material.toon.specular_grad_blend_type = blend_type;
            material.toon.sphere_map_texture = Some(1);
            material.toon.sphere_map_blend_type = blend_type;
            material.specular_layers = vec![layer(1)];
            material.diffuse_layers.push(MaterialLayer {
                texture: Some(1),
                blend_type: match blend_type {
                    MaterialBlendType::Translucent => LayerBlendType::Translucent,
                    MaterialBlendType::Additive => LayerBlendType::Additive,
                    MaterialBlendType::Modulate => LayerBlendType::Modulate,
                    MaterialBlendType::None => LayerBlendType::Modulate2,
                },
            });
            let draw = |graph: [Rgba; 8], mode| {
                let mut material = material.clone();
                material.draw_blend_mode = mode;
                let images: [(&str, ColorData, &[Rgba]); 2] = [
                    ("a", ColorData::ARGB8, &graph),
                    ("b", ColorData::ARGB8, &sub),
                ];
                let model = model(&dx, material, &images);
                dx.set_model_material_draw_add_color(&model, 0, 20, 10, 5)
                    .unwrap();
                render(&dx, &model)
            };
            let expected = draw(straight, DrawBlendMode::Alpha);
            let actual = draw(premultiplied, DrawBlendMode::PmaAlpha);
            for band in 0..8 {
                let (a, b) = (
                    actual.pixel(band * 8 + 3, 9),
                    expected.pixel(band * 8 + 3, 9),
                );
                assert!(
                    a[..3].iter().zip(&b[..3]).all(|(a, b)| a.abs_diff(*b) <= 1),
                    "{material_type:?} {blend_type:?} {band} {a:?} {b:?}"
                );
            }
        }
    }
    dx.end().unwrap();
}

#[test]
fn 光を加える画素を画像の有無によらず加える() {
    let _lock = common::lock();
    let dx = init();
    Lights::DEFAULT.set(&dx);
    // 乗算済みアルファの画像で、光を加える画素。
    let light = [200, 100, 50, 0];
    let plain = Material {
        draw_blend_mode: DrawBlendMode::PmaAlpha,
        diffuse_layers: vec![layer(0)],
        ..overwrite()
    };
    let textures: [(&str, ColorData, &[Rgba]); 4] = [
        ("a", ColorData::ARGB8, &[light; 8]),
        ("b", ColorData::ARGB8, &[[60, 90, 120, 128]; 8]),
        ("白", ColorData::ARGB8, &[WHITE; 8]),
        (
            "平ら",
            ColorData::XRGB8,
            &[normal_pixel([0.0, 0.0, 1.0]); 8],
        ),
    ];
    let draw = |material: &Material| render(&dx, &model(&dx, material.clone(), &textures));
    let sub = |blend_type| {
        let mut material = plain.clone();
        material.diffuse_layers.push(MaterialLayer {
            texture: Some(1),
            blend_type,
        });
        material
    };
    let expected = |_| {
        let reference = Reference {
            material: &plain,
            lights: Lights {
                // 鏡面反射光には、アルファの0を掛ける。
                specular: [0.0; 3],
                ..Lights::DEFAULT
            },
            graph: floats(light),
            specular_map: None,
        };
        // 乗算済みアルファの描画では、色に材質の不透明度を掛ける。
        let opacity = f64::from(plain.diffuse.a);
        let color = rgb(reference.normal()).map(|value| value * opacity);
        let [r, g, b] = add(color, rgb(floats(BACK)));
        [r, g, b, 1.0]
    };
    let mut specular = plain.clone();
    specular.specular_layers = vec![layer(2)];
    let mut normal = plain.clone();
    normal.normal_layers = vec![layer(3)];
    for (label, material) in [
        ("画像なし", &plain),
        ("スペキュラマップ", &specular),
        ("法線マップ", &normal),
        // 重ねる色にも、アルファの0を掛ける。
        ("2枚目を加算", &sub(LayerBlendType::Additive)),
    ] {
        assert_bands(&draw(material), expected, label);
    }
    // 半透明で重ねると、割合の分だけ残る。アルファが少しだけある画素も、ほぼ同じ色になる。
    dx.set_use_lighting(false);
    for alpha in [0, 1, 4, 80, 128, 255] {
        let light = [200, 100, 50, alpha];
        let expected = |_| {
            let [light, sub, back] = [light, [60, 90, 120, 128], BACK].map(floats);
            let rate = sub[3];
            let alpha = lerp(light[3], rate, rate);
            let diffuse = floats([200, 150, 100, 230]);
            let [r, g, b] = std::array::from_fn(|i| {
                // アルファまでの色は、アルファで割って元の色に戻せる。超える部分は、加える光。
                let covered = light[i].min(light[3]);
                let base = if covered > 0.0 {
                    covered / light[3] * alpha
                } else {
                    0.0
                };
                let color = lerp(base + light[i] - covered, sub[i] * alpha, rate);
                color * diffuse[i] * diffuse[3] + back[i] * (1.0 - alpha * diffuse[3])
            });
            [r, g, b, 1.0]
        };
        let images: [(&str, ColorData, &[Rgba]); 2] = [
            ("a", ColorData::ARGB8, &[light; 8]),
            ("b", ColorData::ARGB8, &[[60, 90, 120, 128]; 8]),
        ];
        let model = model(&dx, sub(LayerBlendType::Translucent), &images);
        assert_bands(&render(&dx, &model), expected, &format!("半透明 {alpha}"));
    }
    dx.end().unwrap();
}

/// アルファを使わない設定なのに、0のアルファが残る画面。色は[200, 100, 50]。
fn transparent_target(dx: &Dx) -> dxrust::Graph {
    // 小数の画面は、描いたときのアルファをそのまま持つ。
    let options = GraphOptions {
        draw_valid: Some(ScreenOptions {
            alpha_channel: false,
            channel_format: ChannelFormat::new(4, ChannelType::F16).unwrap(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let target = dx.make_graph_with_options(8, 1, &options).unwrap();
    dx.set_draw_screen(&target).unwrap();
    clear(dx, [200, 100, 50, 0]);
    dx.set_draw_screen(DrawScreen::Back).unwrap();
    set_ortho_camera(dx);
    target
}

#[test]
fn アルファを持たない画面のアルファを使わない() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(false);
    let target = transparent_target(&dx);
    let mut material = overwrite();
    material.diffuse = color_f(WHITE);
    material.diffuse_layers = vec![layer(0), layer(1)];
    let images: [(&str, ColorData, &[Rgba]); 2] = [
        ("a", ColorData::ARGB8, &GRAPH),
        ("b", ColorData::ARGB8, &GRAPH),
    ];
    let model = model(&dx, material, &images);
    dx.set_model_texture_graph(&model, 1, &target, false)
        .unwrap();
    let color = floats([200, 100, 50, 255]);
    assert_bands(&render(&dx, &model), |_| color, "2枚目");
    dx.reset_model_texture_graph(&model, 1).unwrap();
    dx.set_model_texture_graph(&model, 0, &target, false)
        .unwrap();
    // 2枚目は、左右が逆の座標で読む。
    let expected = |band: usize| {
        let sub = floats(GRAPH[7 - band]);
        std::array::from_fn(|i| lerp(color[i], sub[i], sub[3]))
    };
    assert_bands(&render(&dx, &model), expected, "1枚目");
    // 2枚目の画像を使わない種類でも、1枚目のアルファは1とみなす。
    let value = ModelMaterialType::MatSpecPowerCmpGreaterEqual { cmp: 0.0 };
    dx.set_model_material_type(&model, 0, value).unwrap();
    assert_bands(&render(&dx, &model), |_| [1.0; 4], "材質の値");
    dx.end().unwrap();
}

#[test]
fn 材質の画像でもアルファを持たない画面のアルファを使わない() {
    let _lock = common::lock();
    let dx = init();
    let target = transparent_target(&dx);
    // `set_ortho_camera`は、ライトを使わない設定にする。
    dx.set_use_lighting(true);
    Lights::DEFAULT.set(&dx);
    let color = floats([200, 100, 50, 255]);
    let mut base = with_type(overwrite(), MaterialType::Toon);
    base.toon.diffuse_grad_blend_type = MaterialBlendType::None;
    base.toon.specular_grad_blend_type = MaterialBlendType::None;
    let blend = MaterialBlendType::Translucent;
    let check = |material: Material, specular_map: Option<[f64; 4]>, label: &str| {
        let model = model(&dx, material.clone(), &[("a", ColorData::ARGB8, &GRAPH)]);
        dx.set_model_texture_graph(&model, 0, &target, false)
            .unwrap();
        let expected = |_| {
            let reference = Reference {
                material: &material,
                lights: Lights::DEFAULT,
                graph: [1.0; 4],
                specular_map,
            };
            match material.toon.material_type {
                MaterialType::Toon => reference.toon(|_| color, |_| color),
                _ => reference.toon2(white, Some(color)),
            }
        };
        assert_bands(&render(&dx, &model), expected, label);
    };

    let mut diffuse = base.clone();
    diffuse.toon.diffuse_grad_blend_type = blend;
    diffuse.toon.diffuse_grad_texture = GradTexture::Texture(0);
    check(diffuse, None, "拡散光");
    let mut specular = base.clone();
    specular.toon.specular_grad_blend_type = blend;
    specular.toon.specular_grad_texture = GradTexture::Texture(0);
    check(specular.clone(), None, "鏡面反射光");
    specular.specular_layers = vec![layer(0)];
    check(specular, Some(color), "スペキュラマップ");
    let mut sphere = with_type(base, MaterialType::Toon2);
    sphere.toon.sphere_map_texture = Some(0);
    sphere.toon.sphere_map_blend_type = blend;
    check(sphere, None, "スフィアマップ");
    dx.end().unwrap();
}

/// 関数で加えた2枚目のディフューズマップは、原典の既定の値と同じく、半透明で重ねる。
#[test]
fn 後から2枚目のディフューズマップを加える() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(false);
    let mut material = overwrite();
    material.diffuse = color_f(WHITE);
    material.diffuse_layers = vec![layer(0)];
    let images: [(&str, ColorData, &[Rgba]); 2] = [
        ("a", ColorData::ARGB8, &GRAPH),
        ("b", ColorData::ARGB8, &SUB),
    ];
    let model = model(&dx, material, &images);
    dx.set_model_material_sub_diffuse_map_texture(&model, 0, Some(1))
        .unwrap();
    let expected = |band: usize| {
        // 読み込むときに1枚だけなら、2組目の座標は残らず、1組目の座標で読む。
        let (base, sub) = (floats(GRAPH[band]), floats(SUB[band]));
        std::array::from_fn(|i| lerp(base[i], sub[i], sub[3]))
    };
    assert_bands(&render(&dx, &model), expected, "2枚目");
    dx.end().unwrap();
}

/// 画面の左端から`x`の範囲を覆う、奥行き`z`の、`material`番目の材質の面。
fn left_polygon(material: usize, x: f64, z: f64) -> SourceMesh {
    let h = f64::from(HEIGHT);
    let points = [(0.0, 0.0), (x, 0.0), (x, h), (0.0, h)].map(|(x, y)| ortho(x, y, z));
    polygon(material, &points)
}

#[test]
fn 材質ごとの種類の値と足す色を使う() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(false);
    let mut material = overwrite();
    material.diffuse = color_f([100, 100, 100, 255]);
    material.specular = color_f([51, 51, 51, 0]);
    // 手前ほど幅が狭い面。
    let meshes = (0..4)
        .map(|index| {
            let index_f = f64::from(index);
            left_polygon(
                index as usize,
                16.0 * (index_f + 1.0),
                20.0 + 10.0 * index_f,
            )
        })
        .collect();
    let model = load(&dx, source(meshes, vec![material; 4]));
    dx.set_model_material_draw_add_color(&model, 1, 10, 20, 30)
        .unwrap();
    dx.set_model_material_draw_add_color(&model, 2, 40, 0, -50)
        .unwrap();
    // 0.2の値は、範囲の1/4の位置にある。
    let value = ModelMaterialType::MatSpecLuminanceUnorm { min: 0.1, max: 0.5 };
    dx.set_model_material_type(&model, 3, value).unwrap();
    let image = render(&dx, &model);
    for (x, expected) in [
        (8, [100, 100, 100]),
        (24, [110, 120, 130]),
        (40, [140, 100, 50]),
        (56, [64, 64, 64]),
    ] {
        let actual = image.pixel(x, 20);
        for (actual, expected) in actual.into_iter().zip(expected) {
            assert!(actual.abs_diff(expected) <= 1, "{x} {actual:?}");
        }
    }
    dx.end().unwrap();
}

#[test]
fn 後から半透明にした材質を不透明な材質の後に描く() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(false);
    let color = |rgba| Material {
        diffuse: color_f(rgba),
        ..Default::default()
    };
    // 手前の面を、先に置く。
    let meshes = vec![left_polygon(0, 64.0, 20.0), left_polygon(1, 64.0, 60.0)];
    let materials = vec![color([200, 0, 0, 255]), color([0, 100, 0, 255])];
    let model = load(&dx, source(meshes, materials));
    assert_eq!(render(&dx, &model).pixel(8, 8), [200, 0, 0, 255]);
    dx.set_model_material_draw_blend_mode(&model, 0, BlendMode::Add, 255)
        .unwrap();
    // 奥の面を先に描かないと、背景に加えた色になる。
    assert_eq!(render(&dx, &model).pixel(8, 8), [200, 100, 0, 255]);
    dx.end().unwrap();
}

#[test]
fn シャドウマップには2枚目のアルファも使う() {
    let _lock = common::lock();
    let dx = init();
    let mut material = overwrite();
    material.draw_blend_mode = DrawBlendMode::Alpha;
    material.alpha_test = Some(dxrust_model::AlphaTest {
        function: dxrust_model::CompareFunction::GreaterEqual,
        reference: 100,
    });
    material.diffuse_layers = vec![layer(0), layer(1)];
    let (clear_color, solid) = ([0, 0, 0, 0], [0, 0, 0, 255]);
    let images: [(&str, ColorData, &[Rgba]); 2] = [
        ("a", ColorData::ARGB8, &[clear_color, solid]),
        (
            "b",
            ColorData::ARGB8,
            &[clear_color, clear_color, solid, clear_color],
        ),
    ];
    let model = model(&dx, material, &images);
    // 影の形は、材質の種類によらない。
    for material_type in [
        ModelMaterialType::Normal,
        ModelMaterialType::MatSpecPowerCmpGreaterEqual { cmp: 0.0 },
    ] {
        dx.set_model_material_type(&model, 0, material_type)
            .unwrap();
        let map = dx.make_shadow_map(64, 64).unwrap();
        dx.set_shadow_map_light_direction(&map, v(0.0, 0.0, 1.0))
            .unwrap();
        dx.set_shadow_map_draw_area(&map, v(-32.0, -32.0, 0.0), v(32.0, 32.0, 100.0))
            .unwrap();
        dx.shadow_map_draw(&map, || dx.draw_model(&model)).unwrap();
        let depths = read_back_shadow_map(&dx, &map).unwrap();
        let is_drawn = |x: usize| depths[32 * 64 + x] < 0.9;
        // 2枚目は左右が逆なので、左から2番目の1/4だけが加わる。
        let columns = [8, 24, 40, 56].map(is_drawn);
        assert_eq!(columns, [false, true, true, true], "{material_type:?}");
    }
    dx.end().unwrap();
}

#[test]
fn 差し替えた画像と変えた材質で描く() {
    let _lock = common::lock();
    let dx = init();
    dx.set_use_lighting(false);
    let mut material = overwrite();
    material.diffuse = color_f(WHITE);
    material.diffuse_layers = vec![layer(0)];
    let model = model(&dx, material, &[("a", ColorData::XRGB8, &GRAPH)]);
    let shared = dx.duplicate_model(&model).unwrap();
    let sub = alpha_graph(&dx, 8, &SUB);
    dx.set_model_texture_graph(&model, 0, &sub, true).unwrap();
    dx.set_model_texture_sample_filter_mode(&model, 0, DrawMode::Nearest)
        .unwrap();
    assert_bands(&render(&dx, &model), |band| floats(SUB[band]), "差し替え");
    let opaque = |band: usize| {
        let [r, g, b, _] = floats(GRAPH[band]);
        [r, g, b, 1.0]
    };
    assert_bands(&render(&dx, &shared), opaque, "共有するモデル");
    dx.reset_model_texture_graph(&model, 0).unwrap();
    assert_bands(&render(&dx, &model), opaque, "元の画像");
    // 加えたテクスチャを使う。
    let index = dx.add_model_texture_graph(&model, "", &sub, true).unwrap();
    dx.set_model_texture_sample_filter_mode(&model, index, DrawMode::Nearest)
        .unwrap();
    dx.set_model_material_diffuse_map_texture(&model, 0, Some(index))
        .unwrap();
    dx.set_model_material_diffuse_color(&model, 0, color_f([255, 0, 255, 255]))
        .unwrap();
    let expected = |band: usize| {
        let [r, _, b, a] = floats(SUB[band]);
        [r, 0.0, b, a]
    };
    assert_bands(&render(&dx, &model), expected, "加えた画像");
    assert_bands(&render(&dx, &shared), opaque, "共有するモデル");
    dx.set_model_material_diffuse_map_texture(&model, 0, None)
        .unwrap();
    assert_bands(&render(&dx, &model), |_| [1.0, 0.0, 1.0, 1.0], "画像なし");
    // 頂点の色は、このモデルの材質の色になる。
    dx.refresh_model_vertex_color_from_material(&model).unwrap();
    dx.set_model_use_vertex_diffuse_color(&shared, true)
        .unwrap();
    let expected = |band: usize| {
        let [r, _, b, _] = floats(GRAPH[band]);
        [r, 0.0, b, 1.0]
    };
    assert_bands(&render(&dx, &shared), expected, "頂点の色");
    dx.end().unwrap();
}

#[test]
fn 描画先と同じ画像は使えない() {
    let _lock = common::lock();
    let dx = init();
    Lights::DEFAULT.set(&dx);
    let target = dx.make_screen(8, 8, true).unwrap();
    type SetImage = fn(&mut Material);
    let set: [(&str, SetImage); 7] = [
        ("ディフューズマップ", |m| {
            m.diffuse_layers = vec![layer(0)]
        }),
        ("2枚目", |m| {
            m.diffuse_layers = vec![layer(1), layer(0)];
        }),
        ("スペキュラマップ", |m| {
            m.specular_layers = vec![layer(0)]
        }),
        ("法線マップ", |m| m.normal_layers = vec![layer(0)]),
        ("拡散光のグラデーション", |m| {
            m.toon.material_type = MaterialType::Toon;
            m.toon.diffuse_grad_texture = GradTexture::Texture(0);
        }),
        ("鏡面反射光のグラデーション", |m| {
            m.toon.material_type = MaterialType::Toon;
            m.toon.specular_grad_texture = GradTexture::Texture(0);
        }),
        ("スフィアマップ", |m| {
            m.toon.material_type = MaterialType::Toon2;
            m.toon.sphere_map_texture = Some(0);
        }),
    ];
    for (name, set) in set {
        let mut material = overwrite();
        set(&mut material);
        let images: [(&str, ColorData, &[Rgba]); 2] = [
            ("a", ColorData::XRGB8, &GRAPH),
            ("b", ColorData::XRGB8, &GRAPH),
        ];
        let model = model(&dx, material, &images);
        dx.set_model_texture_graph(&model, 0, &target, false)
            .unwrap();
        dx.set_draw_screen(&target).unwrap();
        clear(&dx, [1, 2, 3, 4]);
        let result: Result<(), Error> = dx.draw_model(&model);
        assert_eq!(
            result,
            Err(dxrust::GraphicsError::DrawScreenInUse.into()),
            "{name}"
        );
        let image = read_back_graph_surface(&dx, &target, 0, 0).unwrap();
        let pixel = common::graph::rgba(image.get_pixel(4, 4).unwrap());
        assert_eq!(pixel, [1, 2, 3, 4], "{name}");
        dx.set_draw_screen(DrawScreen::Back).unwrap();
        set_ortho_camera(&dx);
        dx.set_use_lighting(true);
        dx.draw_model(&model).unwrap();
    }
    dx.end().unwrap();
}
