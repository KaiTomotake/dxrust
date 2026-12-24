//! モデルの材質とテクスチャの設定の試験。
//!
//! 番号と既定値は、原典の`DxLib.h`、`DxModel.cpp`、`DxModelLoader1.cpp`から決めた。

#![cfg(windows)]

mod common;

use std::{collections::HashMap, path::Path};

use common::{
    TempDir,
    graph::{Rgba, alpha_graph, base_image, opaque_graph, rgba},
    model::{f, layer, load, load_with_images, polygon, source, texture, textured_polygon},
    scene::FACING,
};
use dxrust::{
    Blend,
    BlendDesc,
    BlendMode,
    BlendOp,
    CmpType,
    ColorData,
    ColorF,
    CoreError,
    CustomBlend,
    DrawMode,
    Dx,
    Error,
    FileError,
    GradTexture,
    Graph,
    LoadModelOptions,
    MaterialBlendType,
    MaterialParam,
    Model,
    ModelMaterialType,
    ModelTextureOptions,
    ModelVertex,
    SaveMv1Options,
    TextureAddressMode,
    VectorD,
    testing::{model_data, model_textures, read_back_graph_surface},
};
use dxrust_model::{
    AddressMode,
    AlphaTest,
    CompareFunction,
    DrawBlendMode,
    FilterMode,
    LayerBlendType,
    Material,
    MaterialLayer,
    MaterialToon,
    MaterialType,
    SourceMesh,
    SourceModel,
    Texture,
    save_mv1,
};

fn init() -> Dx {
    common::builder().init().unwrap()
}

fn rgb(r: f32, g: f32, b: f32, a: f32) -> ColorF {
    ColorF::new(r, g, b, a)
}

fn mesh(material: usize) -> SourceMesh {
    let points = [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0)];
    let points = points.map(|(x, y)| (VectorD::new(x, y, 0.0), [x as f32, y as f32]));
    textured_polygon(material, &points)
}

/// 材質が3つ、テクスチャが3つのモデル。
fn model_source(materials: [Material; 3]) -> SourceModel {
    SourceModel {
        textures: ["a", "b", "c"].map(texture).to_vec(),
        ..source((0..3).map(mesh).collect(), materials.to_vec())
    }
}

/// どの値も既定値と違う材質。
fn special() -> Material {
    let typed = |texture, blend_type| MaterialLayer {
        texture: Some(texture),
        blend_type,
    };
    Material {
        name: "特別".to_owned(),
        diffuse: rgb(0.1, 0.2, 0.3, 0.4),
        ambient: rgb(0.5, 0.6, 0.7, 0.8),
        specular: rgb(0.9, 1.0, 1.1, 1.2),
        emissive: rgb(1.3, 1.4, 1.5, 1.6),
        power: 17.0,
        diffuse_layers: vec![
            typed(0, LayerBlendType::Translucent),
            typed(1, LayerBlendType::Modulate2),
        ],
        specular_layers: vec![layer(1)],
        normal_layers: vec![layer(2)],
        emissive_layers: vec![layer(0)],
        shininess_layers: vec![layer(1)],
        reflection_factor_layers: vec![layer(2)],
        alpha_test: Some(AlphaTest {
            function: CompareFunction::GreaterEqual,
            reference: 77,
        }),
        draw_blend_mode: DrawBlendMode::Add,
        draw_blend_param: 200,
        toon: MaterialToon {
            material_type: MaterialType::Toon2,
            diffuse_grad_texture: GradTexture::Gradation,
            specular_grad_texture: GradTexture::Texture(1),
            diffuse_grad_blend_type: MaterialBlendType::Translucent,
            specular_grad_blend_type: MaterialBlendType::None,
            sphere_map_texture: Some(2),
            sphere_map_blend_type: MaterialBlendType::Additive,
            outline_width: 0.25,
            outline_dot_width: 1.5,
            outline_color: rgb(0.2, 0.4, 0.6, 0.8),
        },
    }
}

/// 公開している関数で得られる、材質のすべての値。
#[derive(Debug, Clone, PartialEq)]
struct Values {
    name: String,
    material_type: ModelMaterialType,
    colors: [ColorF; 4],
    power: f32,
    maps: [Option<usize>; 7],
    grads: [GradTexture; 2],
    sphere: Option<usize>,
    blend_types: [MaterialBlendType; 3],
    outline: (f32, f32, ColorF),
    blend: (BlendMode, u8),
    alpha_test: Option<(CmpType, u8)>,
    add_color: (i32, i32, i32),
}

fn values(dx: &Dx, model: &Model, index: usize) -> Values {
    let get = || {
        Ok::<_, Error>(Values {
            name: dx.model_material_name(model, index)?,
            material_type: dx.model_material_type(model, index)?,
            colors: [
                dx.model_material_diffuse_color(model, index)?,
                dx.model_material_ambient_color(model, index)?,
                dx.model_material_specular_color(model, index)?,
                dx.model_material_emissive_color(model, index)?,
            ],
            power: dx.model_material_specular_power(model, index)?,
            maps: [
                dx.model_material_diffuse_map_texture(model, index)?,
                dx.model_material_sub_diffuse_map_texture(model, index)?,
                dx.model_material_specular_map_texture(model, index)?,
                dx.model_material_normal_map_texture(model, index)?,
                dx.model_material_emissive_map_texture(model, index)?,
                dx.model_material_shininess_map_texture(model, index)?,
                dx.model_material_reflection_factor_map_texture(model, index)?,
            ],
            grads: [
                dx.model_material_diffuse_grad_texture(model, index)?,
                dx.model_material_specular_grad_texture(model, index)?,
            ],
            sphere: dx.model_material_sphere_map_texture(model, index)?,
            blend_types: [
                dx.model_material_diffuse_grad_blend_type(model, index)?,
                dx.model_material_specular_grad_blend_type(model, index)?,
                dx.model_material_sphere_map_blend_type(model, index)?,
            ],
            outline: (
                dx.model_material_outline_width(model, index)?,
                dx.model_material_outline_dot_width(model, index)?,
                dx.model_material_outline_color(model, index)?,
            ),
            blend: dx.model_material_draw_blend_mode(model, index)?,
            alpha_test: dx.model_material_draw_alpha_test(model, index)?,
            add_color: dx.model_material_draw_add_color(model, index)?,
        })
    };
    get().unwrap()
}

/// 既定の材質の値。
fn default_values() -> Values {
    let black = rgb(0.0, 0.0, 0.0, 0.0);
    Values {
        name: String::new(),
        material_type: ModelMaterialType::Normal,
        colors: [rgb(1.0, 1.0, 1.0, 1.0), black, black, black],
        power: 0.0,
        maps: [None; 7],
        grads: [GradTexture::Default; 2],
        sphere: None,
        blend_types: [
            MaterialBlendType::Modulate,
            MaterialBlendType::Additive,
            MaterialBlendType::Modulate,
        ],
        outline: (0.0, 0.0, rgb(0.0, 0.0, 0.0, 1.0)),
        blend: (BlendMode::Alpha, 255),
        alpha_test: None,
        add_color: (0, 0, 0),
    }
}

/// `special`の値。
fn special_values() -> Values {
    Values {
        name: "特別".to_owned(),
        material_type: ModelMaterialType::Toon2,
        colors: [
            rgb(0.1, 0.2, 0.3, 0.4),
            rgb(0.5, 0.6, 0.7, 0.8),
            rgb(0.9, 1.0, 1.1, 1.2),
            rgb(1.3, 1.4, 1.5, 1.6),
        ],
        power: 17.0,
        maps: [
            Some(0),
            Some(1),
            Some(1),
            Some(2),
            Some(0),
            Some(1),
            Some(2),
        ],
        grads: [GradTexture::Gradation, GradTexture::Texture(1)],
        sphere: Some(2),
        blend_types: [
            MaterialBlendType::Translucent,
            MaterialBlendType::None,
            MaterialBlendType::Additive,
        ],
        outline: (0.25, 1.5, rgb(0.2, 0.4, 0.6, 0.8)),
        blend: (BlendMode::Add, 200),
        alpha_test: Some((CmpType::GreaterEqual, 77)),
        add_color: (0, 0, 0),
    }
}

/// 結果が、`name`の引数の誤りであることを確かめる。
#[track_caller]
fn assert_invalid<T: std::fmt::Debug>(result: Result<T, Error>, name: &str) {
    match result {
        Err(Error::Core(CoreError::InvalidArgument { name: actual, .. })) => {
            assert_eq!(actual, name);
        }
        result => panic!("{name}: {result:?}"),
    }
}

#[test]
fn ファイルの材質の値を返す() {
    let _lock = common::lock();
    let dx = init();
    let named = Material {
        name: "2番目".to_owned(),
        ..Default::default()
    };
    let model = load(&dx, model_source([Material::default(), special(), named]));
    assert_eq!(dx.model_material_num(&model), Ok(3));
    assert_eq!(values(&dx, &model, 0), default_values());
    assert_eq!(values(&dx, &model, 1), special_values());
    assert_eq!(dx.model_material_name(&model, 2).unwrap(), "2番目");
    dx.end().unwrap();
}

/// 材質の値を1つ変える関数と、変えた後の値。
type Change<'a> = (
    &'a str,
    &'a dyn Fn(&Dx, &Model, usize) -> Result<(), Error>,
    &'a dyn Fn(&mut Values),
);

#[test]
fn 指定した材質の指定した値だけを変える() {
    let _lock = common::lock();
    let dx = init();
    let (a, b, c, d) = (
        rgb(0.25, -0.5, 1e6, 0.75),
        rgb(4.0, 3.0, 2.0, 1.0),
        rgb(0.0, 0.0, 0.0, 0.0),
        rgb(-1e6, 9.0, 8.0, 7.0),
    );
    let unorm = ModelMaterialType::MatSpecPowerClipUnorm {
        min: 1.0,
        max: 5.0,
        clip: 2.0,
    };
    let changes: &[Change<'_>] = &[
        (
            "種類",
            &|dx, m, i| dx.set_model_material_type(m, i, unorm),
            &|v| v.material_type = unorm,
        ),
        (
            "拡散光",
            &|dx, m, i| dx.set_model_material_diffuse_color(m, i, a),
            &|v| v.colors[0] = a,
        ),
        (
            "環境光",
            &|dx, m, i| dx.set_model_material_ambient_color(m, i, b),
            &|v| v.colors[1] = b,
        ),
        (
            "鏡面反射光",
            &|dx, m, i| dx.set_model_material_specular_color(m, i, c),
            &|v| v.colors[2] = c,
        ),
        (
            "自己発光",
            &|dx, m, i| dx.set_model_material_emissive_color(m, i, d),
            &|v| v.colors[3] = d,
        ),
        (
            "鋭さ",
            &|dx, m, i| dx.set_model_material_specular_power(m, i, 0.0),
            &|v| v.power = 0.0,
        ),
        (
            "ディフューズマップ",
            &|dx, m, i| dx.set_model_material_diffuse_map_texture(m, i, Some(2)),
            &|v| v.maps[0] = Some(2),
        ),
        (
            "2枚目",
            &|dx, m, i| dx.set_model_material_sub_diffuse_map_texture(m, i, Some(0)),
            &|v| v.maps[1] = Some(0),
        ),
        (
            "スペキュラマップ",
            &|dx, m, i| dx.set_model_material_specular_map_texture(m, i, Some(0)),
            &|v| v.maps[2] = Some(0),
        ),
        (
            "法線マップ",
            &|dx, m, i| dx.set_model_material_normal_map_texture(m, i, Some(0)),
            &|v| v.maps[3] = Some(0),
        ),
        (
            "エミッシブマップ",
            &|dx, m, i| dx.set_model_material_emissive_map_texture(m, i, Some(2)),
            &|v| v.maps[4] = Some(2),
        ),
        (
            "シャイニネスマップ",
            &|dx, m, i| dx.set_model_material_shininess_map_texture(m, i, Some(2)),
            &|v| v.maps[5] = Some(2),
        ),
        (
            "反射率マップ",
            &|dx, m, i| dx.set_model_material_reflection_factor_map_texture(m, i, Some(0)),
            &|v| v.maps[6] = Some(0),
        ),
        (
            "拡散光のグラデーション",
            &|dx, m, i| dx.set_model_material_diffuse_grad_texture(m, i, GradTexture::Texture(2)),
            &|v| v.grads[0] = GradTexture::Texture(2),
        ),
        (
            "鏡面反射光のグラデーション",
            &|dx, m, i| dx.set_model_material_specular_grad_texture(m, i, GradTexture::Gradation),
            &|v| v.grads[1] = GradTexture::Gradation,
        ),
        (
            "スフィアマップ",
            &|dx, m, i| dx.set_model_material_sphere_map_texture(m, i, Some(0)),
            &|v| v.sphere = Some(0),
        ),
        (
            "拡散光の合成",
            &|dx, m, i| {
                dx.set_model_material_diffuse_grad_blend_type(m, i, MaterialBlendType::None)
            },
            &|v| v.blend_types[0] = MaterialBlendType::None,
        ),
        (
            "鏡面反射光の合成",
            &|dx, m, i| {
                dx.set_model_material_specular_grad_blend_type(m, i, MaterialBlendType::Modulate)
            },
            &|v| v.blend_types[1] = MaterialBlendType::Modulate,
        ),
        (
            "スフィアマップの合成",
            &|dx, m, i| {
                dx.set_model_material_sphere_map_blend_type(m, i, MaterialBlendType::Translucent)
            },
            &|v| v.blend_types[2] = MaterialBlendType::Translucent,
        ),
        (
            "輪郭線の太さ",
            &|dx, m, i| dx.set_model_material_outline_width(m, i, 3.5),
            &|v| v.outline.0 = 3.5,
        ),
        (
            "輪郭線の画面での太さ",
            &|dx, m, i| dx.set_model_material_outline_dot_width(m, i, 4.5),
            &|v| v.outline.1 = 4.5,
        ),
        (
            "輪郭線の色",
            &|dx, m, i| dx.set_model_material_outline_color(m, i, d),
            &|v| v.outline.2 = d,
        ),
        (
            "合成",
            &|dx, m, i| dx.set_model_material_draw_blend_mode(m, i, BlendMode::Sub, 0),
            &|v| v.blend = (BlendMode::Sub, 0),
        ),
        (
            "アルファテスト",
            &|dx, m, i| dx.set_model_material_draw_alpha_test(m, i, Some((CmpType::NotEqual, 255))),
            &|v| v.alpha_test = Some((CmpType::NotEqual, 255)),
        ),
        (
            "足す色",
            &|dx, m, i| dx.set_model_material_draw_add_color(m, i, -300, 2, i32::MAX),
            &|v| v.add_color = (-300, 2, i32::MAX),
        ),
    ];
    let base = load(
        &dx,
        model_source([special(), special(), Material::default()]),
    );
    for (name, set, change) in changes {
        for index in [1, 2] {
            // データを共有するモデルで試し、ほかのモデルが変わらないことも確かめる。
            let model = dx.duplicate_model(&base).unwrap();
            set(&dx, &model, index).unwrap();
            let mut expected = [special_values(), special_values(), default_values()];
            change(&mut expected[index]);
            for (i, expected) in expected.iter().enumerate() {
                assert_eq!(&values(&dx, &model, i), expected, "{name} {index} {i}");
            }
            assert_eq!(values(&dx, &base, 1), special_values(), "{name}");
            assert_eq!(values(&dx, &base, 2), default_values(), "{name}");
            // 複製は、読み込んだ直後の値になる。
            for copy in [dx.duplicate_model(&model), dx.create_clone_model(&model)] {
                let copy = copy.unwrap();
                assert_eq!(values(&dx, &copy, 1), special_values(), "{name}");
                assert_eq!(values(&dx, &copy, 2), default_values(), "{name}");
            }
        }
        // 材質がなければ、どの値も変えない。
        assert_invalid(set(&dx, &base, 3), "material_index");
        assert_eq!(values(&dx, &base, 2), default_values(), "{name}");
    }
    dx.end().unwrap();
}

#[test]
fn すべての材質の値を変える() {
    let _lock = common::lock();
    let dx = init();
    let color = rgb(0.1, 0.7, 0.3, 0.0);
    let material_type = ModelMaterialType::MatSpecLuminanceCmpGreaterEqual { cmp: 0.5 };
    type Set<'a> = &'a dyn Fn(&Dx, &Model) -> Result<(), Error>;
    type Change<'a> = &'a dyn Fn(&mut Values);
    let changes: [(&str, Set<'_>, Change<'_>); 10] = [
        (
            "種類",
            &|dx, m| dx.set_model_material_type_all(m, material_type),
            &|v| v.material_type = material_type,
        ),
        (
            "拡散光の合成",
            &|dx, m| {
                dx.set_model_material_diffuse_grad_blend_type_all(m, MaterialBlendType::Additive)
            },
            &|v| v.blend_types[0] = MaterialBlendType::Additive,
        ),
        (
            "鏡面反射光の合成",
            &|dx, m| {
                dx.set_model_material_specular_grad_blend_type_all(
                    m,
                    MaterialBlendType::Translucent,
                )
            },
            &|v| v.blend_types[1] = MaterialBlendType::Translucent,
        ),
        (
            "スフィアマップの合成",
            &|dx, m| dx.set_model_material_sphere_map_blend_type_all(m, MaterialBlendType::None),
            &|v| v.blend_types[2] = MaterialBlendType::None,
        ),
        (
            "輪郭線の太さ",
            &|dx, m| dx.set_model_material_outline_width_all(m, 6.0),
            &|v| v.outline.0 = 6.0,
        ),
        (
            "輪郭線の画面での太さ",
            &|dx, m| dx.set_model_material_outline_dot_width_all(m, 7.0),
            &|v| v.outline.1 = 7.0,
        ),
        (
            "輪郭線の色",
            &|dx, m| dx.set_model_material_outline_color_all(m, color),
            &|v| v.outline.2 = color,
        ),
        (
            "合成",
            &|dx, m| dx.set_model_material_draw_blend_mode_all(m, BlendMode::NoBlend, 3),
            &|v| v.blend = (BlendMode::NoBlend, 3),
        ),
        (
            "アルファテスト",
            &|dx, m| dx.set_model_material_draw_alpha_test_all(m, Some((CmpType::Less, 9))),
            &|v| v.alpha_test = Some((CmpType::Less, 9)),
        ),
        (
            "足す色",
            &|dx, m| dx.set_model_material_draw_add_color_all(m, 1, -2, 3),
            &|v| v.add_color = (1, -2, 3),
        ),
    ];
    let base = load(
        &dx,
        model_source([special(), Material::default(), special()]),
    );
    for (name, set, change) in changes {
        let model = dx.duplicate_model(&base).unwrap();
        set(&dx, &model).unwrap();
        let mut expected = [special_values(), default_values(), special_values()];
        for (i, expected) in expected.iter_mut().enumerate() {
            change(expected);
            assert_eq!(&values(&dx, &model, i), expected, "{name} {i}");
        }
        assert_eq!(values(&dx, &base, 1), default_values(), "{name}");
    }
    let model = dx.duplicate_model(&base).unwrap();
    dx.set_model_material_draw_alpha_test_all(&model, None)
        .unwrap();
    assert_eq!(dx.model_material_draw_alpha_test(&model, 0), Ok(None));
    dx.end().unwrap();
}

#[test]
fn 材質の種類と値を変える() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, model_source([(); 3].map(|()| Material::default())));
    use ModelMaterialType::*;
    let (min, max, clip) = (-1.0, 2.0, 0.5);
    for material_type in [
        MatSpecLuminanceUnorm { min, max },
        Toon,
        MatSpecLuminanceClipUnorm { min, max, clip },
        Toon2,
        MatSpecLuminanceCmpGreaterEqual { cmp: 0.25 },
        Normal,
        MatSpecPowerUnorm { min, max },
        MatSpecPowerClipUnorm { min, max, clip },
        MatSpecPowerCmpGreaterEqual { cmp: 0.75 },
    ] {
        dx.set_model_material_type(&model, 1, material_type)
            .unwrap();
        assert_eq!(dx.model_material_type(&model, 1), Ok(material_type));
        // 使えない値では、変えない。
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for invalid in [
                MatSpecLuminanceUnorm { min: value, max },
                MatSpecLuminanceUnorm { min, max: value },
                MatSpecPowerClipUnorm {
                    min,
                    max,
                    clip: value,
                },
                MatSpecPowerCmpGreaterEqual { cmp: value },
            ] {
                assert_invalid(
                    dx.set_model_material_type(&model, 1, invalid),
                    "material_type",
                );
                assert_invalid(
                    dx.set_model_material_type_all(&model, invalid),
                    "material_type",
                );
                assert_eq!(dx.model_material_type(&model, 1), Ok(material_type));
            }
        }
    }
    assert_eq!(dx.model_material_type(&model, 0), Ok(Normal));
    // 値が必要な種類がファイルに記録されていれば、値は0になる。
    let mut material = Material::default();
    material.toon.material_type = MaterialType::MatSpecPowerClipUnorm;
    let model = load(&dx, model_source([(); 3].map(|()| material.clone())));
    assert_eq!(
        dx.model_material_type(&model, 2),
        Ok(MatSpecPowerClipUnorm {
            min: 0.0,
            max: 0.0,
            clip: 0.0
        })
    );
    dx.end().unwrap();
}

#[test]
fn 使えない値では材質を変えない() {
    let _lock = common::lock();
    let dx = init();
    let model = load(
        &dx,
        model_source([special(), special(), Material::default()]),
    );
    let mut colors = vec![rgb(0.0, 1_000_001.0, 0.0, 0.0), rgb(0.0, 0.0, -1.1e6, 0.0)];
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        colors.push(rgb(value, 0.0, 0.0, 0.0));
        colors.push(rgb(0.0, 0.0, 0.0, value));
        assert_invalid(
            dx.set_model_material_specular_power(&model, 0, value),
            "power",
        );
        assert_invalid(
            dx.set_model_material_outline_width(&model, 0, value),
            "width",
        );
        assert_invalid(
            dx.set_model_material_outline_width_all(&model, value),
            "width",
        );
        assert_invalid(
            dx.set_model_material_outline_dot_width(&model, 0, value),
            "width",
        );
        assert_invalid(
            dx.set_model_material_outline_dot_width_all(&model, value),
            "width",
        );
    }
    assert_invalid(
        dx.set_model_material_specular_power(&model, 0, -0.1),
        "power",
    );
    assert_invalid(
        dx.set_model_material_outline_width(&model, 0, -0.1),
        "width",
    );
    assert_invalid(
        dx.set_model_material_outline_dot_width_all(&model, -0.1),
        "width",
    );
    for color in colors {
        for result in [
            dx.set_model_material_diffuse_color(&model, 0, color),
            dx.set_model_material_ambient_color(&model, 0, color),
            dx.set_model_material_specular_color(&model, 0, color),
            dx.set_model_material_emissive_color(&model, 0, color),
            dx.set_model_material_outline_color(&model, 0, color),
            dx.set_model_material_outline_color_all(&model, color),
        ] {
            assert_invalid(result, "color");
        }
    }
    let desc = BlendDesc {
        src: Blend::One,
        dest: Blend::Zero,
        op: BlendOp::Add,
    };
    let custom = BlendMode::Custom(CustomBlend {
        rgb: desc,
        alpha: desc,
    });
    assert_invalid(
        dx.set_model_material_draw_blend_mode(&model, 0, custom, 5),
        "blend_mode",
    );
    assert_invalid(
        dx.set_model_material_draw_blend_mode_all(&model, custom, 5),
        "blend_mode",
    );
    let grad = GradTexture::Texture(3);
    for result in [
        dx.set_model_material_diffuse_map_texture(&model, 0, Some(3)),
        dx.set_model_material_sub_diffuse_map_texture(&model, 0, Some(3)),
        dx.set_model_material_specular_map_texture(&model, 0, Some(3)),
        dx.set_model_material_normal_map_texture(&model, 0, Some(3)),
        dx.set_model_material_emissive_map_texture(&model, 0, Some(3)),
        dx.set_model_material_shininess_map_texture(&model, 0, Some(3)),
        dx.set_model_material_reflection_factor_map_texture(&model, 0, Some(usize::MAX)),
        dx.set_model_material_diffuse_grad_texture(&model, 0, grad),
        dx.set_model_material_specular_grad_texture(&model, 0, grad),
        dx.set_model_material_sphere_map_texture(&model, 0, Some(3)),
    ] {
        assert_invalid(result, "texture_index");
    }
    assert_eq!(values(&dx, &model, 0), special_values());
    assert_eq!(values(&dx, &model, 2), default_values());
    dx.end().unwrap();
}

#[test]
fn 画像を取り除く() {
    let _lock = common::lock();
    let dx = init();
    let model = load(
        &dx,
        model_source([special(), special(), Material::default()]),
    );
    type Set = fn(&Dx, &Model, usize, Option<usize>) -> Result<(), Error>;
    let setters: [Set; 7] = [
        Dx::set_model_material_diffuse_map_texture,
        Dx::set_model_material_sub_diffuse_map_texture,
        Dx::set_model_material_specular_map_texture,
        Dx::set_model_material_normal_map_texture,
        Dx::set_model_material_emissive_map_texture,
        Dx::set_model_material_shininess_map_texture,
        Dx::set_model_material_reflection_factor_map_texture,
    ];
    for (index, set) in setters.into_iter().enumerate() {
        let maps = |material| values(&dx, &model, material).maps;
        let mut expected = special_values().maps;
        // 1枚目を取り除いても、2枚目は残る。もう一度取り除いても、変わらない。
        expected[index] = None;
        for _ in 0..2 {
            set(&dx, &model, 0, None).unwrap();
            assert_eq!(maps(0), expected, "{index}");
        }
        set(&dx, &model, 0, special_values().maps[index]).unwrap();
        assert_eq!(maps(0), special_values().maps, "{index}");
        // 1枚もない材質では、1枚目がないまま、2枚目を設定できる。
        set(&dx, &model, 2, None).unwrap();
        assert_eq!(maps(2), [None; 7], "{index}");
        set(&dx, &model, 2, Some(2)).unwrap();
        let mut expected = [None; 7];
        expected[index] = Some(2);
        assert_eq!(maps(2), expected, "{index}");
        set(&dx, &model, 2, None).unwrap();
        assert_eq!(maps(2), [None; 7], "{index}");
    }
    dx.set_model_material_sphere_map_texture(&model, 0, None)
        .unwrap();
    assert_eq!(dx.model_material_sphere_map_texture(&model, 0), Ok(None));
    dx.end().unwrap();
}

#[test]
fn 合成の方法と比べ方をすべて使える() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, model_source([(); 3].map(|()| Material::default())));
    use BlendMode::*;
    for mode in [
        NoBlend,
        Alpha,
        Add,
        Sub,
        Mul,
        DestColor,
        InvDestColor,
        InvSrc,
        MulAlpha,
        AlphaX4,
        AddX4,
        SrcColor,
        HalfAdd,
        PmaAlpha,
        PmaAdd,
        PmaSub,
        PmaInvSrc,
        PmaAlphaX4,
        PmaAddX4,
        SpineNormal,
        SpineAdditive,
        SpineMultiply,
        SpineScreen,
        DstRgbSrcA,
        InvDestColorA,
        MulA,
        PmaInvDestColorA,
        PmaMulA,
    ] {
        dx.set_model_material_draw_blend_mode(&model, 0, mode, 8)
            .unwrap();
        assert_eq!(dx.model_material_draw_blend_mode(&model, 0), Ok((mode, 8)));
    }
    for cmp in [
        CmpType::Never,
        CmpType::Less,
        CmpType::Equal,
        CmpType::LessEqual,
        CmpType::Greater,
        CmpType::NotEqual,
        CmpType::GreaterEqual,
        CmpType::Always,
    ] {
        dx.set_model_material_draw_alpha_test(&model, 0, Some((cmp, 8)))
            .unwrap();
        assert_eq!(
            dx.model_material_draw_alpha_test(&model, 0),
            Ok(Some((cmp, 8)))
        );
    }
    // ファイルの値のうち、設定できる範囲の外のもの。
    for (file, expected) in [(-1, 0), (0, 0), (255, 255), (256, 255)] {
        let material = Material {
            draw_blend_mode: DrawBlendMode::Xor,
            draw_blend_param: file,
            alpha_test: Some(AlphaTest {
                function: CompareFunction::Greater,
                reference: file,
            }),
            ..Default::default()
        };
        let model = load(&dx, model_source([(); 3].map(|()| material.clone())));
        assert_eq!(
            dx.model_material_draw_blend_mode(&model, 1),
            Ok((Alpha, expected)),
            "{file}"
        );
        assert_eq!(
            dx.model_material_draw_alpha_test(&model, 1),
            Ok(Some((CmpType::Greater, expected))),
            "{file}"
        );
    }
    dx.end().unwrap();
}

#[test]
fn ファイルの使えない色を使える範囲に収める() {
    let _lock = common::lock();
    let dx = init();
    let broken = |power| {
        let [nan, inf] = [f32::NAN, f32::INFINITY];
        let mut material = Material {
            diffuse: rgb(nan, inf, -inf, 0.5),
            ambient: rgb(2e6, -2e6, 1e6, -1e6),
            specular: rgb(-0.5, nan, 0.0, inf),
            emissive: rgb(0.0, 0.0, inf, nan),
            power,
            ..Default::default()
        };
        material.toon.outline_color = rgb(inf, nan, 0.25, 1.0);
        material
    };
    let powers = [f32::NAN, f32::INFINITY, -1.0];
    let model = load(&dx, model_source(powers.map(broken)));
    for (index, power) in [0.0, 1e6, 0.0].into_iter().enumerate() {
        let values = values(&dx, &model, index);
        assert_eq!(
            values.colors,
            [
                rgb(0.0, 1e6, -1e6, 0.5),
                rgb(1e6, -1e6, 1e6, -1e6),
                rgb(-0.5, 0.0, 0.0, 1e6),
                rgb(0.0, 0.0, 1e6, 0.0),
            ]
        );
        assert_eq!(values.outline.2, rgb(1e6, 0.0, 0.25, 1.0));
        assert_eq!(values.power, power);
    }
    // 使える値は、大きくても変えない。
    let fine = Material {
        power: 5e6,
        ..Default::default()
    };
    let model = load(&dx, model_source([(); 3].map(|()| fine.clone())));
    assert_eq!(dx.model_material_specular_power(&model, 0), Ok(5e6));
    dx.end().unwrap();
}

#[test]
fn 変えた材質とテクスチャを保存する() {
    let _lock = common::lock();
    let dx = init();
    let dir = TempDir::new();
    let image = base_image(ColorData::XRGB8, 1, &[[1, 2, 3, 255]]);
    dx.save_base_image_to_png(dir.0.join("d.png"), &image, 0)
        .unwrap();
    let mut source = model_source([Material::default(), special(), Material::default()]);
    for (texture, name) in source.textures.iter_mut().zip(["d.png"; 3]) {
        texture.color_file_path = Some(name.to_owned());
    }
    let options = LoadModelOptions::default();
    let file = save_mv1(
        &source.build(&options).unwrap(),
        None,
        &SaveMv1Options::default(),
    )
    .unwrap();
    let model = dx.load_model(dir.write("a.mv1", file)).unwrap();
    let shared = dx.duplicate_model(&model).unwrap();

    let color = rgb(0.75, 0.5, 0.25, 1.0);
    dx.set_model_material_diffuse_color(&model, 0, color)
        .unwrap();
    dx.set_model_material_type(&model, 0, ModelMaterialType::Toon)
        .unwrap();
    dx.set_model_material_draw_blend_mode(&model, 0, BlendMode::Mul, 9)
        .unwrap();
    dx.set_model_material_draw_alpha_test(&model, 0, Some((CmpType::Equal, 4)))
        .unwrap();
    let mirror = (TextureAddressMode::Mirror, TextureAddressMode::Border);
    let options = ModelTextureOptions {
        color_file_path: Some("d.png".to_owned()),
        address_mode: mirror,
        filter_mode: DrawMode::Nearest,
        bump_image: Some(0.5),
        reverse: true,
        bmp32_all_zero_alpha_to_xrgb8: true,
        ..Default::default()
    };
    assert_eq!(dx.add_model_texture(&model, "追加", &options), Ok(3));
    let user = opaque_graph(&dx, 1, &[[9, 9, 9, 255]]);
    assert_eq!(
        dx.add_model_texture_graph(&model, "画像", &user, false),
        Ok(4)
    );
    dx.set_model_material_specular_map_texture(&model, 0, Some(4))
        .unwrap();
    dx.set_model_material_sphere_map_texture(&model, 2, Some(3))
        .unwrap();
    dx.set_model_texture_address_mode(
        &model,
        1,
        TextureAddressMode::Border,
        TextureAddressMode::Wrap,
    )
    .unwrap();
    let expected = [0, 1, 2].map(|index| values(&dx, &model, index));

    let path = dir.0.join("b.mv1");
    dx.save_model_to_mv1_file(&model, &path, None, &SaveMv1Options::default())
        .unwrap();
    let saved = dx.load_model(&path).unwrap();
    for (index, expected) in expected.iter().enumerate() {
        assert_eq!(&values(&dx, &saved, index), expected, "{index}");
    }
    let textures = model_data(&dx, &saved).unwrap().textures().to_vec();
    assert_eq!(textures.len(), 5);
    assert_eq!(textures[1].address_mode_u, AddressMode::Border);
    assert_eq!(textures[1].address_mode_v, AddressMode::Wrap);
    assert_eq!(
        textures[3],
        Texture {
            name: "追加".to_owned(),
            color_file_path: Some("d.png".to_owned()),
            alpha_file_path: None,
            bump_image_next_pixel_length: Some(0.5),
            address_mode_u: AddressMode::Mirror,
            address_mode_v: AddressMode::Border,
            filter_mode: FilterMode::Nearest,
            reverse: true,
            bmp32_all_zero_alpha_to_xrgb8: true,
            scale: [1.0; 2],
        }
    );
    assert_eq!(textures[4].name, "画像");
    assert_eq!(textures[4].color_file_path, None);
    // 渡した画像そのものは、保存されない。
    assert_eq!(dx.model_texture_size(&saved, 4), Ok(None));

    // データを共有するモデルを保存しても、ほかのモデルの変更は入らない。
    dx.save_model_to_mv1_file(&shared, &path, None, &SaveMv1Options::default())
        .unwrap();
    let saved = dx.load_model(&path).unwrap();
    assert_eq!(values(&dx, &saved, 0), default_values());
    assert_eq!(dx.model_texture_num(&saved), Ok(3));
    dx.end().unwrap();
}

/// 画像の大きさと、すべての画素。
fn pixels(dx: &Dx, graph: &Graph) -> (u32, Vec<Rgba>) {
    let (width, height) = dx.graph_size(graph).unwrap();
    let image = read_back_graph_surface(dx, graph, 0, 0).unwrap();
    let pixels = (0..width * height)
        .map(|i| {
            rgba(
                image
                    .get_pixel((i % width) as i32, (i / width) as i32)
                    .unwrap(),
            )
        })
        .collect();
    (width, pixels)
}

/// `index`番目のテクスチャの画像の画素。
fn texture_pixels(dx: &Dx, model: &Model, index: usize) -> (u32, Vec<Rgba>) {
    let graph = dx.model_texture_graph(model, index).unwrap().unwrap();
    // 描画に使う画像と同じもの。
    let drawn = &model_textures(dx, model).unwrap()[index];
    assert_eq!(pixels(dx, drawn.as_ref().unwrap()), pixels(dx, &graph));
    pixels(dx, &graph)
}

/// 画像のファイルと、それを使うモデルのファイルを置いたフォルダー。
struct Folder(TempDir);

impl Folder {
    fn new() -> Self {
        Self(TempDir::new())
    }

    fn image(&self, dx: &Dx, name: &str, color_data: ColorData, width: u32, pixels: &[Rgba]) {
        dx.save_base_image_to_png(
            self.0.0.join(name),
            &base_image(color_data, width, pixels),
            0,
        )
        .unwrap();
    }

    fn load(&self, dx: &Dx, textures: Vec<Texture>, options: &LoadModelOptions) -> Model {
        let mapped = Material {
            diffuse_layers: vec![layer(0)],
            ..Default::default()
        };
        let source = SourceModel {
            textures,
            ..source(vec![mesh(0)], vec![mapped])
        };
        let data = source.build(&LoadModelOptions::default()).unwrap();
        let file = save_mv1(&data, None, &SaveMv1Options::default()).unwrap();
        dx.load_model_with_options(self.0.write("model.mv1", file), options)
            .unwrap()
    }
}

const RED: Rgba = [255, 0, 0, 255];
const GREEN: Rgba = [0, 255, 0, 255];
const GLASS: Rgba = [10, 20, 30, 128];
const WHITE: Rgba = [255; 4];

#[test]
fn テクスチャの情報を返す() {
    let _lock = common::lock();
    let dx = init();
    let second = Texture {
        name: "名前".to_owned(),
        color_file_path: Some("b".to_owned()),
        alpha_file_path: Some("c".to_owned()),
        bump_image_next_pixel_length: Some(0.25),
        address_mode_u: AddressMode::Mirror,
        address_mode_v: AddressMode::Border,
        filter_mode: FilterMode::Bilinear,
        ..texture("b")
    };
    let empty = Texture {
        name: String::new(),
        color_file_path: None,
        filter_mode: FilterMode::Other,
        address_mode_u: AddressMode::Wrap,
        ..texture("")
    };
    let glass = [GLASS; 6];
    let mut source = model_source([(); 3].map(|()| Material::default()));
    source.textures = vec![texture("a"), second, empty];
    let model = load_with_images(
        &dx,
        source,
        &[
            ("a", ColorData::ARGB8, 2, &glass),
            ("b", ColorData::XRGB8, 1, &glass[..1]),
            ("c", ColorData::XRGB8, 1, &glass[..1]),
        ],
    );
    assert_eq!(dx.model_texture_num(&model), Ok(3));
    type Row<'a> = (
        &'a str,
        Option<&'a str>,
        Option<&'a str>,
        Option<f32>,
        (TextureAddressMode, TextureAddressMode),
        DrawMode,
        Option<(u32, u32)>,
        bool,
    );
    use TextureAddressMode::*;
    let expected: [Row<'_>; 3] = [
        (
            "a",
            Some("a"),
            None,
            None,
            (Clamp, Clamp),
            DrawMode::Nearest,
            Some((2, 3)),
            true,
        ),
        (
            "名前",
            Some("b"),
            Some("c"),
            Some(0.25),
            (Mirror, Border),
            DrawMode::Bilinear,
            Some((1, 1)),
            true,
        ),
        (
            "",
            None,
            None,
            None,
            (Wrap, Clamp),
            DrawMode::Bilinear,
            None,
            false,
        ),
    ];
    for (i, (name, color, alpha, bump, address, filter, size, semi_trans)) in
        expected.into_iter().enumerate()
    {
        assert_eq!(dx.model_texture_name(&model, i).unwrap(), name);
        let path = dx.model_texture_color_file_path(&model, i).unwrap();
        assert_eq!(path.as_deref(), color);
        let path = dx.model_texture_alpha_file_path(&model, i).unwrap();
        assert_eq!(path.as_deref(), alpha);
        assert_eq!(dx.model_texture_bump_image(&model, i), Ok(bump));
        assert_eq!(dx.model_texture_address_mode(&model, i), Ok(address));
        assert_eq!(dx.model_texture_sample_filter_mode(&model, i), Ok(filter));
        assert_eq!(dx.model_texture_size(&model, i), Ok(size));
        assert_eq!(dx.model_texture_semi_trans_state(&model, i), Ok(semi_trans));
        assert_eq!(
            dx.model_texture_graph(&model, i).unwrap().is_some(),
            size.is_some()
        );
    }
    dx.end().unwrap();
}

#[test]
fn テクスチャの設定をモデルごとに変える() {
    let _lock = common::lock();
    let dx = init();
    let mut source = model_source([(); 3].map(|()| Material::default()));
    source.textures = vec![texture("a"), texture("a")];
    let model = load_with_images(&dx, source, &[("a", ColorData::XRGB8, 1, &[RED])]);
    let shared = dx.duplicate_model(&model).unwrap();
    use TextureAddressMode::*;
    for modes in [
        (Wrap, Mirror),
        (Mirror, Border),
        (Border, Clamp),
        (Clamp, Wrap),
    ] {
        dx.set_model_texture_address_mode(&model, 1, modes.0, modes.1)
            .unwrap();
        assert_eq!(dx.model_texture_address_mode(&model, 1), Ok(modes));
    }
    for mode in [DrawMode::Bilinear, DrawMode::Anisotropic, DrawMode::Nearest] {
        dx.set_model_texture_sample_filter_mode(&model, 1, mode)
            .unwrap();
        assert_eq!(dx.model_texture_sample_filter_mode(&model, 1), Ok(mode));
    }
    dx.set_model_texture_sample_filter_mode(&model, 1, DrawMode::Bilinear)
        .unwrap();
    for (model, index) in [(&model, 0), (&shared, 1)] {
        assert_eq!(
            dx.model_texture_address_mode(model, index),
            Ok((Clamp, Clamp))
        );
        assert_eq!(
            dx.model_texture_sample_filter_mode(model, index),
            Ok(DrawMode::Nearest)
        );
    }
    dx.end().unwrap();
}

#[test]
fn テクスチャがなければエラーにする() {
    let _lock = common::lock();
    let dx = init();
    let model = load(&dx, model_source([(); 3].map(|()| Material::default())));
    let graph = opaque_graph(&dx, 1, &[RED]);
    for index in [3, usize::MAX] {
        let (clamp, nearest) = (TextureAddressMode::Clamp, DrawMode::Nearest);
        for result in [
            dx.model_texture_name(&model, index).map(drop),
            dx.set_model_texture_color_file_path(&model, index, None),
            dx.model_texture_color_file_path(&model, index).map(drop),
            dx.set_model_texture_alpha_file_path(&model, index, None),
            dx.model_texture_alpha_file_path(&model, index).map(drop),
            dx.set_model_texture_graph(&model, index, &graph, true),
            dx.reset_model_texture_graph(&model, index),
            dx.model_texture_graph(&model, index).map(drop),
            dx.set_model_texture_address_mode(&model, index, clamp, clamp),
            dx.model_texture_address_mode(&model, index).map(drop),
            dx.model_texture_size(&model, index).map(drop),
            dx.model_texture_semi_trans_state(&model, index).map(drop),
            dx.set_model_texture_bump_image(&model, index, None),
            dx.model_texture_bump_image(&model, index).map(drop),
            dx.set_model_texture_sample_filter_mode(&model, index, nearest),
            dx.model_texture_sample_filter_mode(&model, index).map(drop),
        ] {
            assert_invalid(result, "texture_index");
        }
    }
    for result in [
        dx.model_material_name(&model, 3).map(drop),
        dx.model_material_type(&model, 3).map(drop),
        dx.model_material_diffuse_color(&model, 3).map(drop),
        dx.model_material_normal_map_texture(&model, 3).map(drop),
        dx.model_material_draw_add_color(&model, 3).map(drop),
    ] {
        assert_invalid(result, "material_index");
    }
    dx.end().unwrap();
}

#[test]
fn 画像を差し替えて元に戻す() {
    let _lock = common::lock();
    let dx = init();
    let mut source = model_source([(); 3].map(|()| Material::default()));
    source.materials[0].diffuse_layers = vec![layer(0)];
    source.textures = vec![texture("a"), texture("a")];
    let model = load_with_images(&dx, source, &[("a", ColorData::XRGB8, 1, &[RED])]);
    let shared = dx.duplicate_model(&model).unwrap();
    let green = alpha_graph(&dx, 2, &[GREEN, GREEN]);
    // 半透明かは、画像ではなく、渡した値で決まる。
    for semi_trans in [true, false] {
        dx.set_model_texture_graph(&model, 0, &green, semi_trans)
            .unwrap();
        assert_eq!(texture_pixels(&dx, &model, 0), (2, vec![GREEN; 2]));
        assert_eq!(dx.model_texture_size(&model, 0), Ok(Some((2, 1))));
        assert_eq!(dx.model_texture_semi_trans_state(&model, 0), Ok(semi_trans));
        assert_eq!(dx.model_semi_trans_state(&model), Ok(semi_trans));
    }
    assert_eq!(texture_pixels(&dx, &model, 1), (1, vec![RED]));
    assert_eq!(texture_pixels(&dx, &shared, 0), (1, vec![RED]));
    // 渡した画像を破棄しても、使い続ける。
    dx.set_model_texture_graph(&model, 0, &green, true).unwrap();
    drop(green);
    assert_eq!(texture_pixels(&dx, &model, 0), (2, vec![GREEN; 2]));
    assert_eq!(
        texture_pixels(&dx, &dx.duplicate_model(&model).unwrap(), 0).0,
        1
    );
    for _ in 0..2 {
        dx.reset_model_texture_graph(&model, 0).unwrap();
        assert_eq!(texture_pixels(&dx, &model, 0), (1, vec![RED]));
        assert_eq!(dx.model_texture_semi_trans_state(&model, 0), Ok(false));
        assert_eq!(dx.model_semi_trans_state(&model), Ok(false));
    }
    dx.end().unwrap();
}

#[test]
fn 画像のファイルを変える() {
    let _lock = common::lock();
    let dx = init();
    let folder = Folder::new();
    folder.image(&dx, "a.png", ColorData::XRGB8, 1, &[RED]);
    folder.image(&dx, "b.png", ColorData::ARGB8, 2, &[GREEN, GLASS]);
    folder.image(&dx, "c.png", ColorData::XRGB8, 1, &[[100, 0, 0, 255]]);
    folder.image(&dx, "d_a.png", ColorData::XRGB8, 1, &[[50, 0, 0, 255]]);
    folder.image(&dx, "d.png", ColorData::XRGB8, 1, &[GREEN]);
    folder.0.write("broken.png", b"abc");
    let model = folder.load(&dx, vec![texture("a.png")], &LoadModelOptions::default());
    let shared = dx.duplicate_model(&model).unwrap();
    let set_color = |path| dx.set_model_texture_color_file_path(&model, 0, path);
    let set_alpha = |path| dx.set_model_texture_alpha_file_path(&model, 0, path);
    // パスは、現在のフォルダーではなく、モデルのファイルのフォルダーを基準にする。
    set_color(Some("b.png")).unwrap();
    let both = (2, vec![GREEN, GLASS]);
    assert_eq!(texture_pixels(&dx, &model, 0), both);
    assert_eq!(dx.model_texture_semi_trans_state(&model, 0), Ok(true));
    assert_eq!(texture_pixels(&dx, &shared, 0), (1, vec![RED]));
    let paths = || {
        let color = dx.model_texture_color_file_path(&model, 0).unwrap();
        (color, dx.model_texture_alpha_file_path(&model, 0).unwrap())
    };
    let some = |path: &str| Some(path.to_owned());
    assert_eq!(paths(), (some("b.png"), None));
    // 複製したモデルも、同じフォルダーを基準にする。
    let cloned = dx.create_clone_model(&model).unwrap();
    dx.set_model_texture_color_file_path(&cloned, 0, Some("a.png"))
        .unwrap();
    assert_eq!(texture_pixels(&dx, &cloned, 0), (1, vec![RED]));

    // 失敗したら、画像も設定も変わらない。
    let check_open = |result: Result<(), Error>, name: &str| match result {
        Err(Error::Core(CoreError::File(FileError::Open { path, .. }))) => {
            assert!(path.ends_with(name), "{path:?}");
        }
        result => panic!("{name}: {result:?}"),
    };
    check_open(set_color(Some("ない.png")), "ない.png");
    check_open(set_alpha(Some("ない2.png")), "ない2.png");
    assert!(set_color(Some("broken.png")).is_err());
    assert!(set_alpha(Some("broken.png")).is_err());
    assert_eq!(paths(), (some("b.png"), None));
    assert_eq!(texture_pixels(&dx, &model, 0), both);

    set_color(Some("a.png")).unwrap();
    set_alpha(Some("c.png")).unwrap();
    assert_eq!(paths(), (some("a.png"), some("c.png")));
    assert_eq!(texture_pixels(&dx, &model, 0), (1, vec![[255, 0, 0, 100]]));
    // 色の画像がなければ、白になる。
    set_color(None).unwrap();
    assert_eq!(
        texture_pixels(&dx, &model, 0),
        (1, vec![[255, 255, 255, 100]])
    );
    set_alpha(None).unwrap();
    assert!(dx.model_texture_graph(&model, 0).unwrap().is_none());
    assert_eq!(dx.model_texture_semi_trans_state(&model, 0), Ok(false));
    // アルファの画像を指定しなければ、`_a`を付けた名前を探す。
    set_color(Some("d.png")).unwrap();
    assert_eq!(texture_pixels(&dx, &model, 0), (1, vec![[0, 255, 0, 50]]));

    // 差し替えた画像は、ファイルを変えても使い続ける。
    let user = opaque_graph(&dx, 1, &[WHITE]);
    dx.set_model_texture_graph(&model, 0, &user, false).unwrap();
    set_color(Some("a.png")).unwrap();
    assert_eq!(texture_pixels(&dx, &model, 0), (1, vec![WHITE]));
    dx.reset_model_texture_graph(&model, 0).unwrap();
    assert_eq!(texture_pixels(&dx, &model, 0), (1, vec![RED]));

    // 読み込まない設定のモデルでも、後から読み込める。
    let options = LoadModelOptions {
        texture_load: false,
        ..Default::default()
    };
    let missing = Texture {
        alpha_file_path: some("ない.png"),
        ..texture("a.png")
    };
    let lazy = folder.load(&dx, vec![missing], &options);
    assert_eq!(dx.model_texture_size(&lazy, 0), Ok(None));
    dx.set_model_texture_color_file_path(&lazy, 0, Some("b.png"))
        .unwrap();
    // 指定していないアルファの画像がないことは、エラーにしない。
    let (width, pixels) = texture_pixels(&dx, &lazy, 0);
    assert_eq!((width, pixels[0][3]), (8, 255));
    dx.end().unwrap();
}

#[test]
fn 開けていた画像を開けなくなったら変えない() {
    let _lock = common::lock();
    let dx = init();
    let folder = Folder::new();
    folder.image(&dx, "a.png", ColorData::XRGB8, 1, &[RED]);
    folder.image(&dx, "c.png", ColorData::XRGB8, 1, &[[100, 0, 0, 255]]);
    let both = Texture {
        alpha_file_path: Some("c.png".to_owned()),
        ..texture("a.png")
    };
    let model = folder.load(
        &dx,
        vec![both.clone(), both, texture("ない.png")],
        &LoadModelOptions::default(),
    );
    let remove = |name: &str| std::fs::remove_file(folder.0.0.join(name)).unwrap();
    let loaded = (1, vec![[255, 0, 0, 100]]);
    let bump = |index| dx.set_model_texture_bump_image(&model, index, Some(1.0));
    let is_open_error = |result| {
        matches!(
            result,
            Err(Error::Core(CoreError::File(FileError::Open { .. })))
        )
    };
    remove("c.png");
    assert!(is_open_error(bump(0)));
    folder.image(&dx, "c.png", ColorData::XRGB8, 1, &[[100, 0, 0, 255]]);
    remove("a.png");
    assert!(is_open_error(bump(1)));
    for index in [0, 1] {
        assert_eq!(texture_pixels(&dx, &model, index), loaded);
        assert_eq!(dx.model_texture_bump_image(&model, index), Ok(None));
    }
    // 初めから開けなかった画像は、白い画像のまま使い続ける。平らな面の法線マップになる。
    assert_eq!(texture_pixels(&dx, &model, 2), (8, vec![WHITE; 64]));
    bump(2).unwrap();
    assert_eq!(
        texture_pixels(&dx, &model, 2),
        (8, vec![[127, 127, 255, 255]; 64])
    );
    dx.end().unwrap();
}

#[test]
fn 高さの画像を法線マップに変える() {
    let _lock = common::lock();
    let dx = init();
    let folder = Folder::new();
    let gray = |value| [value, value, value, 255];
    folder.image(&dx, "a.png", ColorData::XRGB8, 2, &[gray(0), gray(255)]);
    let model = folder.load(&dx, vec![texture("a.png")], &LoadModelOptions::default());
    let original = (2, vec![gray(0), gray(255)]);
    assert_eq!(texture_pixels(&dx, &model, 0), original);
    // 右の画素との高さの差は1と-1。法線は、(-差, 0, 距離)の向き。
    let normals = |length: f64| {
        let size = length.hypot(1.0);
        // 原典と同じく、`f32`に丸めてから整数にする。
        let to_u8 = |value: f64| ((value as f32 + 1.0) * 127.5) as u8;
        let normal = |slope: f64| [to_u8(-slope / size), 127, to_u8(length / size), 255];
        (2, vec![normal(1.0), normal(-1.0)])
    };
    for length in [1.0, 0.25] {
        dx.set_model_texture_bump_image(&model, 0, Some(length))
            .unwrap();
        assert_eq!(dx.model_texture_bump_image(&model, 0), Ok(Some(length)));
        assert_eq!(
            texture_pixels(&dx, &model, 0),
            normals(length.into()),
            "{length}"
        );
    }
    for invalid in [-0.1, f32::NAN, f32::INFINITY] {
        assert_invalid(
            dx.set_model_texture_bump_image(&model, 0, Some(invalid)),
            "bump_image",
        );
        let options = ModelTextureOptions {
            bump_image: Some(invalid),
            ..Default::default()
        };
        assert_invalid(dx.add_model_texture(&model, "", &options), "bump_image");
    }
    assert_eq!(dx.model_texture_bump_image(&model, 0), Ok(Some(0.25)));
    // 0は、割り算ができる小さい値とみなす。
    dx.set_model_texture_bump_image(&model, 0, Some(0.0))
        .unwrap();
    assert_eq!(texture_pixels(&dx, &model, 0), normals(1e-6));
    dx.set_model_texture_bump_image(&model, 0, None).unwrap();
    assert_eq!(texture_pixels(&dx, &model, 0), original);
    assert_eq!(dx.model_texture_num(&model), Ok(1));
    dx.end().unwrap();
}

#[test]
fn テクスチャを加える() {
    let _lock = common::lock();
    let dx = init();
    let folder = Folder::new();
    folder.image(&dx, "a.png", ColorData::XRGB8, 1, &[RED]);
    folder.image(&dx, "b.png", ColorData::XRGB8, 2, &[RED, GREEN]);
    folder.image(&dx, "c.png", ColorData::XRGB8, 1, &[[100, 0, 0, 255]]);
    let model = folder.load(&dx, vec![texture("a.png")], &LoadModelOptions::default());
    let shared = dx.duplicate_model(&model).unwrap();
    let clamp = TextureAddressMode::Clamp;
    let wrap = TextureAddressMode::Wrap;
    let options = ModelTextureOptions {
        color_file_path: Some("b.png".to_owned()),
        alpha_file_path: Some("c.png".to_owned()),
        address_mode: (clamp, wrap),
        filter_mode: DrawMode::Bilinear,
        reverse: true,
        ..Default::default()
    };
    assert_eq!(dx.add_model_texture(&model, "追加", &options), Ok(1));
    assert_eq!(dx.model_texture_num(&model), Ok(2));
    assert_eq!(dx.model_texture_num(&shared), Ok(1));
    assert_eq!(dx.model_texture_name(&model, 1).unwrap(), "追加");
    // アルファの画像は、大きさを合わせ、色の画像と同じように左右を反転する。
    let reversed = vec![[0, 255, 0, 100], [255, 0, 0, 100]];
    assert_eq!(texture_pixels(&dx, &model, 1), (2, reversed));
    assert_eq!(dx.model_texture_address_mode(&model, 1), Ok((clamp, wrap)));
    assert_eq!(
        dx.model_texture_sample_filter_mode(&model, 1),
        Ok(DrawMode::Bilinear)
    );
    assert_eq!(
        dx.model_texture_alpha_file_path(&model, 1).unwrap(),
        Some("c.png".to_owned())
    );
    // 加えた番号を、材質に使える。複製したモデルでは使えない。
    dx.set_model_material_diffuse_map_texture(&model, 0, Some(1))
        .unwrap();
    assert_eq!(dx.model_semi_trans_state(&model), Ok(true));
    assert_invalid(
        dx.set_model_material_diffuse_map_texture(&shared, 0, Some(1)),
        "texture_index",
    );

    // 既定の設定。
    let plain = ModelTextureOptions {
        color_file_path: Some("b.png".to_owned()),
        ..Default::default()
    };
    assert_eq!(dx.add_model_texture(&model, "", &plain), Ok(2));
    assert_eq!(texture_pixels(&dx, &model, 2), (2, vec![RED, GREEN]));
    let green = opaque_graph(&dx, 1, &[GREEN]);
    assert_eq!(dx.add_model_texture_graph(&model, "g", &green, true), Ok(3));
    assert_eq!(dx.model_texture_name(&model, 3).unwrap(), "g");
    assert_eq!(texture_pixels(&dx, &model, 3), (1, vec![GREEN]));
    assert_eq!(dx.model_texture_semi_trans_state(&model, 3), Ok(true));
    for index in [2, 3] {
        assert_eq!(
            dx.model_texture_address_mode(&model, index),
            Ok((wrap, wrap))
        );
        assert_eq!(
            dx.model_texture_sample_filter_mode(&model, index),
            Ok(DrawMode::Anisotropic)
        );
        assert_eq!(dx.model_texture_bump_image(&model, index), Ok(None));
    }
    assert_eq!(
        dx.add_model_texture_graph(&model, "g", &green, false),
        Ok(4)
    );
    assert_eq!(dx.model_texture_semi_trans_state(&model, 4), Ok(false));

    // 失敗したら、増えない。
    for (color, alpha) in [("ない.png", None), ("a.png", Some("ない.png"))] {
        let options = ModelTextureOptions {
            color_file_path: Some(color.to_owned()),
            alpha_file_path: alpha.map(str::to_owned),
            ..Default::default()
        };
        let result = dx.add_model_texture(&model, "", &options);
        assert!(
            matches!(
                result,
                Err(Error::Core(CoreError::File(FileError::Open { .. })))
            ),
            "{result:?}"
        );
    }
    assert_eq!(dx.model_texture_num(&model), Ok(5));
    dx.end().unwrap();
}

#[test]
fn メモリから読んだモデルは現在のフォルダーから画像を読む() {
    let _lock = common::lock();
    let dx = init();
    let folder = Folder::new();
    folder.image(&dx, "a.png", ColorData::XRGB8, 1, &[GREEN]);
    let mut source = model_source([(); 3].map(|()| Material::default()));
    source.textures = vec![texture("a.png")];
    let model = load_with_images(&dx, source, &[("a.png", ColorData::XRGB8, 1, &[RED])]);
    // 読み込みに使った関数はもう呼べないので、現在のフォルダーになければ、変えない。
    let result = dx.set_model_texture_bump_image(&model, 0, Some(1.0));
    assert!(result.is_err());
    assert_eq!(texture_pixels(&dx, &model, 0), (1, vec![RED]));
    let current = std::env::current_dir().unwrap();
    std::env::set_current_dir(&folder.0.0).unwrap();
    let result = dx.set_model_texture_color_file_path(&model, 0, Some("a.png"));
    let added = dx.load_model_texture("a.png");
    std::env::set_current_dir(current).unwrap();
    result.unwrap();
    assert_eq!(texture_pixels(&dx, &model, 0), (1, vec![GREEN]));
    assert_eq!(pixels(&dx, &added.unwrap()), (1, vec![GREEN]));
    dx.end().unwrap();
}

#[test]
fn 作るときに渡した画像を使い続ける() {
    let _lock = common::lock();
    let dx = init();
    let vertices = [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0)].map(|(x, y)| ModelVertex {
        position: f(VectorD::new(x, y, 0.0)),
        normal: f(FACING),
        diffuse: common::graph::color(WHITE),
        uv: (0.0, 0.0),
    });
    let green = opaque_graph(&dx, 1, &[GREEN]);
    let model = dx
        .create_simple_model(
            &vertices,
            &[0, 1, 2],
            &MaterialParam::default(),
            Some(&green),
            &LoadModelOptions::default(),
        )
        .unwrap();
    assert_eq!(dx.model_material_name(&model, 0).unwrap(), "Material");
    assert_eq!(dx.model_texture_name(&model, 0).unwrap(), "Texture");
    // 画像のファイルがなくても、渡した画像を失わない。
    dx.set_model_texture_bump_image(&model, 0, Some(1.0))
        .unwrap();
    assert_eq!(texture_pixels(&dx, &model, 0), (1, vec![GREEN]));
    let red = opaque_graph(&dx, 1, &[RED]);
    dx.set_model_texture_graph(&model, 0, &red, false).unwrap();
    assert_eq!(texture_pixels(&dx, &model, 0), (1, vec![RED]));
    dx.reset_model_texture_graph(&model, 0).unwrap();
    assert_eq!(texture_pixels(&dx, &model, 0), (1, vec![GREEN]));
    dx.end().unwrap();
}

#[test]
fn モデル用の画像を読み込む() {
    let _lock = common::lock();
    let dx = init();
    let folder = Folder::new();
    let black = [0, 0, 0, 255];
    let image = [black, RED, black, RED, black, RED, black, RED];
    folder.image(&dx, "a.png", ColorData::XRGB8, 4, &image);
    let path = |name: &str| folder.0.0.join(name);
    let graph = dx.load_model_texture(path("a.png")).unwrap();
    // 黒を透過させず、ミップマップを最後まで作る。
    assert_eq!(pixels(&dx, &graph), (4, image.to_vec()));
    assert_eq!(dx.graph_mipmap_count(&graph), Ok(3));
    // アルファの画像と、`.bin`も探す。
    folder.image(&dx, "a_a.png", ColorData::XRGB8, 4, &[[7, 0, 0, 255]; 8]);
    let graph = dx.load_model_texture(path("a.png")).unwrap();
    assert_eq!(pixels(&dx, &graph).1[1], [255, 0, 0, 7]);
    folder.image(&dx, "b.bin", ColorData::XRGB8, 1, &[GREEN]);
    let graph = dx.load_model_texture(path("b.bmp")).unwrap();
    assert_eq!(pixels(&dx, &graph), (1, vec![GREEN]));

    match dx.load_model_texture(path("ない.bmp")) {
        // `.bin`ではなく、指定した名前を返す。
        Err(Error::Core(CoreError::File(FileError::Open { path: actual, .. }))) => {
            assert_eq!(actual, path("ない.bmp"));
        }
        result => panic!("{result:?}"),
    }
    folder.0.write("broken.png", b"abc");
    let error = dx.load_model_texture(path("broken.png")).err();
    assert!(error.is_some());
    assert_eq!(error, dx.load_graph(path("broken.png")).err());
    dx.end().unwrap();
}

#[test]
fn 独自の読み込み関数で画像を読む() {
    let _lock = common::lock();
    let dx = init();
    let folder = Folder::new();
    folder.image(&dx, "a.png", ColorData::XRGB8, 1, &[RED]);
    let files: HashMap<&str, Vec<u8>> =
        [("a.png", std::fs::read(folder.0.0.join("a.png")).unwrap())].into();
    let mut source = model_source([(); 3].map(|()| Material::default()));
    source.textures = vec![texture("a.png"), texture("ない.png")];
    let data = source.build(&LoadModelOptions::default()).unwrap();
    let file = save_mv1(&data, None, &SaveMv1Options::default()).unwrap();
    let mut names = Vec::new();
    let read = |name: &Path| {
        let name = name.to_str().unwrap();
        names.push(name.to_owned());
        files.get(name).cloned()
    };
    let model = dx
        .load_model_from_mem(&file, read, &LoadModelOptions::default())
        .unwrap();
    assert_eq!(names, ["a.png", "a_a.png", "ない.png", "ない_a.png"]);
    assert_eq!(texture_pixels(&dx, &model, 0), (1, vec![RED]));
    assert_eq!(texture_pixels(&dx, &model, 1), (8, vec![WHITE; 64]));
    dx.end().unwrap();
}

#[test]
fn 別のdxのモデルと画像は使えない() {
    let _lock = common::lock();
    let dx = init();
    let old = load(&dx, model_source([(); 3].map(|()| Material::default())));
    let old_graph = opaque_graph(&dx, 1, &[RED]);
    dx.end().unwrap();
    let dx = init();
    let model = load(&dx, model_source([(); 3].map(|()| Material::default())));
    let texture = ModelTextureOptions::default();
    for result in [
        dx.model_material_num(&old).map(drop),
        dx.model_material_name(&old, 0).map(drop),
        dx.set_model_material_type_all(&old, ModelMaterialType::Toon),
        dx.set_model_material_normal_map_texture(&old, 0, Some(0)),
        dx.set_model_material_draw_add_color(&old, 0, 1, 1, 1),
        dx.model_texture_num(&old).map(drop),
        dx.set_model_texture_color_file_path(&old, 0, None),
        dx.add_model_texture(&old, "", &texture).map(drop),
        dx.set_model_texture_graph(&model, 0, &old_graph, true),
        dx.add_model_texture_graph(&model, "", &old_graph, true)
            .map(drop),
    ] {
        assert_eq!(result, Err(Error::HandleOwnerMismatch));
    }
    assert_eq!(dx.model_texture_num(&model), Ok(3));
    dx.end().unwrap();
}

#[test]
fn 法線マップを設定すると接線を作る() {
    let _lock = common::lock();
    let dx = init();
    let mut flat = source(
        vec![polygon(
            0,
            &[
                VectorD::new(0.0, 0.0, 0.0),
                VectorD::new(0.0, 1.0, 0.0),
                VectorD::new(1.0, 0.0, 0.0),
            ],
        )],
        vec![Material::default()],
    );
    flat.textures = vec![texture("a")];
    // 画像の座標がなくても、エラーにしない。
    let model = load(&dx, flat);
    dx.set_model_material_normal_map_texture(&model, 0, Some(0))
        .unwrap();
    dx.end().unwrap();
}
