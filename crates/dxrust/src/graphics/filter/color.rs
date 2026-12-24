//! 画素ごとに色を変えるフィルター。計算は`shaders/filter_color.hlsl`にある。

use std::rc::Rc;

use dxrust_core::{ColorF, ColorU8, Error as CoreError};

use super::{
    super::{
        batch::EffectConstants,
        device::FeatureLevel,
        graph::GraphResource,
        shader::{EffectFile, EffectShader},
        state::DrawMode,
    },
    BrightClipType,
    GraphFilter,
    HueType,
    Pass,
    SubTexture,
    check_not_cube_map,
};
use crate::{Error, app::Inner};

/// シェーダーで、計算の誤差があっても、`Min`と等しい値を`Min`より大きいとみなさないための差。
const STEP_EPSILON: f32 = 0.000_001;

/// `filter_color.hlsl`の処理の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mono,
    BrightClip,
    BrightScale,
    Hsb,
    HsbAbsolute,
    Invert,
    Level,
    TwoColor,
    GradientMap,
    Replacement,
    MultiplyAlpha,
    DivideAlpha,
    FloatColorScale,
    Yuv,
    YuvSubGraph,
}

impl Kind {
    fn shader(self, premul_alpha: bool) -> EffectShader {
        let define = match self {
            Self::Mono => "MONO",
            Self::BrightClip => "BRIGHT_CLIP",
            Self::BrightScale => "BRIGHT_SCALE",
            Self::Hsb => "HSB",
            Self::HsbAbsolute => "HSB_ABSOLUTE",
            Self::Invert => "INVERT",
            Self::Level => "LEVEL",
            Self::TwoColor => "TWO_COLOR",
            Self::GradientMap => "GRADIENT_MAP",
            Self::Replacement => "REPLACEMENT",
            Self::MultiplyAlpha => "MULTIPLY_ALPHA",
            Self::DivideAlpha => "DIVIDE_ALPHA",
            Self::FloatColorScale => "FLOAT_COLOR_SCALE",
            Self::Yuv => "YUV",
            Self::YuvSubGraph => "YUV_SUB_GRAPH",
        };
        EffectShader {
            file: EffectFile::FilterColor,
            define,
            premul_alpha,
            min_feature_level: FeatureLevel::Level9_1,
        }
    }
}

/// このファイルのフィルターが使う、すべてのシェーダー。
#[cfg(feature = "testing")]
pub(in super::super) fn shaders() -> impl Iterator<Item = EffectShader> {
    use Kind::*;
    let premul = [
        BrightClip,
        BrightScale,
        Hsb,
        HsbAbsolute,
        Invert,
        Level,
        TwoColor,
        GradientMap,
        Replacement,
    ];
    let normal = [
        Mono,
        MultiplyAlpha,
        DivideAlpha,
        FloatColorScale,
        Yuv,
        YuvSubGraph,
    ];
    premul.into_iter().map(|kind| kind.shader(true)).chain(
        premul
            .into_iter()
            .chain(normal)
            .map(|kind| kind.shader(false)),
    )
}

/// 0から255の値を、シェーダーの0から1の値にする。
fn unit(value: impl Into<f64>) -> f32 {
    (value.into() / 255.0) as f32
}

fn color(ColorU8 { b, g, r, a }: ColorU8) -> [f32; 4] {
    [r, g, b, a].map(unit)
}

fn flag(value: bool) -> f32 {
    f32::from(u8::from(value))
}

/// 色相が`hue`(0から1)の、最も鮮やかな色。
fn pure_color(hue: f64) -> [f32; 3] {
    [1.0, 2.0 / 3.0, 1.0 / 3.0].map(|offset| {
        let position = (hue + offset).fract() * 6.0;
        ((position - 3.0).abs() - 1.0).clamp(0.0, 1.0) as f32
    })
}

/// `filter`を`source`の画像に適用する計算を作る。周りの画素を使うフィルターなら`None`を返す。
pub(super) fn pass(
    filter: &GraphFilter,
    inner: &Inner,
    source: &GraphResource,
) -> Result<Option<Pass>, Error> {
    let mut constants = EffectConstants::default();
    let mut sub_texture = None;
    let mut discards = false;
    // 定数の並びは、`filter_color.hlsl`の、それぞれの`Constants`と同じにする。
    let shader = match *filter {
        GraphFilter::Mono { cb, cr } => {
            let [cb, cr] = [cb, cr].map(|value| f64::from(value.clamp(-255, 255)) / 510.0);
            // 緑の`cb`の符号は、BT.601の式と逆だが、原典と同じにする。
            let tint = [1.402 * cr, 0.34414 * cb - 0.71414 * cr, 1.772 * cb];
            let [red, green, blue] = tint.map(|value| value as f32);
            constants[0] = [red, green, blue, 0.0];
            Kind::Mono.shader(false)
        }
        GraphFilter::BrightClip {
            clip_type,
            threshold,
            fill,
            premul_alpha,
        } => {
            let direction = match clip_type {
                BrightClipType::Less => -1.0,
                BrightClipType::Greater => 1.0,
            };
            constants[0] = color(fill.unwrap_or_default());
            constants[1] = [unit(threshold), direction, flag(fill.is_some()), 0.0];
            discards = fill.is_none();
            Kind::BrightClip.shader(premul_alpha)
        }
        GraphFilter::BrightScale {
            min,
            max,
            premul_alpha,
        } => {
            let min = i32::from(min.min(254));
            let mut max = i32::from(max.max(1));
            if min == max {
                max += 1;
            }
            constants[0] = [unit(min), 255.0 / (max - min) as f32, 0.0, 0.0];
            Kind::BrightScale.shader(premul_alpha)
        }
        GraphFilter::Hsb {
            hue,
            saturation,
            bright,
            premul_alpha,
        } => {
            let [saturation, bright] =
                [saturation, bright].map(|value| unit(value.clamp(-255, 255)));
            let (kind, [x, y, z]) = match hue {
                HueType::Relative(hue) => {
                    let hue = f64::from(hue.clamp(-180, 180)) / 360.0;
                    (Kind::Hsb, [hue as f32, 0.0, 0.0])
                }
                HueType::Absolute(hue) => {
                    let hue = f64::from(hue.clamp(0, 360)) / 360.0;
                    (Kind::HsbAbsolute, pure_color(hue))
                }
            };
            let saturation = if saturation > 0.0 {
                saturation * 5.0
            } else {
                saturation
            };
            constants[0] = [x, y, z, 1.0 + saturation];
            constants[1] = [1.0 - bright.abs(), bright.max(0.0), 0.0, 0.0];
            kind.shader(premul_alpha)
        }
        GraphFilter::Invert { premul_alpha } => Kind::Invert.shader(premul_alpha),
        GraphFilter::Level {
            min,
            max,
            gamma,
            after_min,
            after_max,
            premul_alpha,
        } => {
            if gamma == 0 {
                let reason = "ガンマ値は1以上でなければなりません";
                return Err(CoreError::invalid_argument("filter", reason).into());
            }
            let (min, scale) = if min < max {
                (unit(min), 255.0 / f32::from(max - min))
            } else {
                // `max`より大きいかどうかで、0か1にする。
                (unit(max) + STEP_EPSILON, 1e9)
            };
            let after_min = after_min.min(after_max);
            constants[0] = [min, scale, 100.0 / gamma as f32, unit(after_min)];
            constants[1][0] = unit(after_max - after_min);
            Kind::Level.shader(premul_alpha)
        }
        GraphFilter::TwoColor {
            threshold,
            low,
            high,
            premul_alpha,
        } => {
            constants[0] = color(low);
            constants[1] = color(high);
            constants[2][0] = unit(threshold);
            Kind::TwoColor.shader(premul_alpha)
        }
        GraphFilter::GradientMap {
            ref map,
            reverse,
            premul_alpha,
        } => {
            let map = map.get(inner)?;
            check_not_cube_map("map", map)?;
            let area = map.area.pixels;
            let [width, height] = [map.texture.width, map.texture.height].map(|size| size as f32);
            constants[0] = [
                (area.left as f32 + 0.5) / width,
                (area.top as f32 + 0.5) / height,
                1.0 / width,
                area.width() as f32,
            ];
            constants[1][0] = flag(reverse);
            sub_texture = Some(SubTexture::Graph(Rc::clone(&map.texture)));
            Kind::GradientMap.shader(premul_alpha)
        }
        GraphFilter::Replacement {
            target,
            next,
            premul_alpha,
        } => {
            constants[0] = color(target);
            constants[1] = color(next);
            Kind::Replacement.shader(premul_alpha)
        }
        GraphFilter::PremulAlpha => Kind::MultiplyAlpha.shader(false),
        GraphFilter::InterpAlpha => Kind::DivideAlpha.shader(false),
        GraphFilter::YuvToRgb {
            ref uv,
            right_alpha,
        } => {
            let (width, _) = source.size();
            let offset = (width / 2) as f32 / source.texture.width as f32;
            let mut kind = Kind::Yuv;
            if let Some(uv) = uv {
                let uv = uv.get(inner)?;
                check_not_cube_map("uv", uv)?;
                let [[scale_x, offset_x, max_x], [scale_y, offset_y, max_y]] =
                    uv_transform(source, uv).ok_or_else(|| {
                        let reason = "元の画像の1倍、2分の1、4分の1のどれかの大きさにしてください";
                        CoreError::invalid_argument("uv", reason)
                    })?;
                constants[0] = [scale_x, scale_y, offset_x, offset_y];
                constants[1] = [max_x, max_y, 0.0, 0.0];
                sub_texture = Some(SubTexture::Graph(Rc::clone(&uv.texture)));
                kind = Kind::YuvSubGraph;
            }
            constants[1][2] = offset;
            constants[1][3] = flag(right_alpha);
            kind.shader(false)
        }
        GraphFilter::FloatColorScale { scale, pre_sub } => {
            let [scale, pre_sub] =
                [scale, pre_sub].map(|ColorF { r, g, b, a }: ColorF| [r, g, b, a]);
            if !scale.iter().chain(&pre_sub).all(|value| value.is_finite()) {
                let reason = "倍率と引く値は、有限の値でなければなりません";
                return Err(CoreError::invalid_argument("filter", reason).into());
            }
            constants[0] = pre_sub;
            constants[1] = scale;
            Kind::FloatColorScale.shader(false)
        }
        GraphFilter::Gauss { .. }
        | GraphFilter::DownScale { .. }
        | GraphFilter::BilateralBlur { .. }
        | GraphFilter::BicubicScale { .. }
        | GraphFilter::Lanczos3Scale { .. }
        | GraphFilter::Ssao { .. } => return Ok(None),
    };
    Ok(Some(Pass {
        shader,
        constants,
        sub_texture,
        sub_sampler: None,
        draw_mode: DrawMode::Nearest,
        discards,
    }))
}

/// `source`のテクスチャの座標を、同じ位置の`uv`のテクスチャの座標に直すための値を、X、Yの順に返す。
/// それぞれ、倍率、足す値、右端または下端の画素の中心の座標。
///
/// `uv`の大きさが、`source`の1倍、2分の1、4分の1のどれでもなければ`None`を返す。
fn uv_transform(source: &GraphResource, uv: &GraphResource) -> Option<[[f32; 3]; 2]> {
    let axis =
        |source_size: u32, source_start: i32, source_texture: u32, size: u32, start, texture| {
            let div = [1, 2, 4]
                .into_iter()
                .find(|&div| size == source_size / div || size == source_size.div_ceil(div))?;
            let (div, texture) = (f64::from(div), f64::from(texture));
            let start = f64::from(start);
            Some(
                [
                    f64::from(source_texture) / (div * texture),
                    (start - f64::from(source_start) / div) / texture,
                    (start + f64::from(size) - 0.5) / texture,
                ]
                .map(|value| value as f32),
            )
        };
    let ((source_width, source_height), (width, height)) = (source.size(), uv.size());
    let (source_area, area) = (source.area.pixels, uv.area.pixels);
    let (source_texture, texture) = (&source.texture, &uv.texture);
    Some([
        axis(
            source_width,
            source_area.left,
            source_texture.width,
            width,
            area.left,
            texture.width,
        )?,
        axis(
            source_height,
            source_area.top,
            source_texture.height,
            height,
            area.top,
            texture.height,
        )?,
    ])
}
