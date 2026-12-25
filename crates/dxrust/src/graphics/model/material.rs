//! 材質の種類と、2枚目以降の画像の使い方。

use dxrust_core::ColorF;
use dxrust_model::{
    GradTexture,
    LayerBlendType,
    Material,
    MaterialBlendType,
    MaterialLayer,
    MaterialType,
    Texture,
};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;

use super::{
    super::{
        Graph,
        Graphics,
        MaterialParam,
        batch::{MATERIAL_MAP_NUM, MaterialMaps},
        depth_fog::TextureAddressMode,
        state::{DrawMode, SamplerKey},
    },
    convert::{filter_draw_mode, to_texture_address_mode},
};
use crate::Error;

/// 鏡面反射光がないとみなす色の成分の上限。原典と同じ値。
const MIN_SPECULAR: f32 = 0.00001;

/// 補間し、範囲の外は端の色にする読み方。
pub(in crate::graphics) const LINEAR_CLAMP: SamplerKey = SamplerKey {
    draw_mode: DrawMode::Bilinear,
    max_anisotropy: 1,
    address: [TextureAddressMode::Clamp; 2],
    largest_mip_map: false,
};

/// 材質の値のうち、モデルのファイルに記録されないもの。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct MaterialExtra {
    /// 材質の種類ごとの値。原典の`TypeParam`に当たる。
    pub(crate) type_params: [f32; 3],
    /// 描く色に足す値。255で、最大の明るさを足す。
    pub(crate) add_color: [i32; 3],
}

/// 描くモデルのテクスチャ。
pub(crate) struct ModelTextureSource<'a> {
    pub(crate) info: &'a Texture,
    pub(crate) graph: Option<&'a Graph>,
    /// `graph`が、読めなかった画像の代わりの白い画像か。
    pub(crate) is_missing: bool,
}

/// 画像と、その読み方。
#[derive(Clone)]
pub(super) struct MapImage {
    pub(super) view: ID3D11ShaderResourceView,
    pub(super) sampler: SamplerKey,
    /// アルファを持たないか。
    is_opaque: bool,
}

impl MapImage {
    pub(super) fn is_opaque(&self) -> bool {
        self.is_opaque
    }
}

pub(super) fn is_toon(material: &Material) -> bool {
    matches!(
        material.toon.material_type,
        MaterialType::Toon | MaterialType::Toon2
    )
}

/// 鏡面反射光の色が、0でないとみなす値か。
pub(super) fn has_specular(ColorF { r, g, b, .. }: ColorF) -> bool {
    [r, g, b].iter().any(|&value| value > MIN_SPECULAR)
}

/// 材質の種類が、材質の値を描くものなら、描く値を返す。原典の`MAT_TYPE`のシェーダーに当たる。
///
/// `scaled`は、色の倍率を掛けた材質。
pub(super) fn parameter_value(
    material_type: MaterialType,
    [min, max, clip]: [f32; 3],
    scaled: &MaterialParam,
) -> Option<f32> {
    use MaterialType::*;
    let ColorF { r, g, b, .. } = scaled.specular;
    let luminance = 0.299 * r + 0.587 * g + 0.114 * b;
    let value = match material_type {
        Normal | Toon | Toon2 => return None,
        MatSpecLuminanceUnorm | MatSpecLuminanceClipUnorm | MatSpecLuminanceCmpGreaterEqual => {
            luminance
        }
        MatSpecPowerUnorm | MatSpecPowerClipUnorm | MatSpecPowerCmpGreaterEqual => scaled.power,
    };
    let step = |edge: f32| f32::from(u8::from(value >= edge));
    let normalized = || {
        if min == max {
            // 幅のない範囲では、`min`以上かどうかだけが決まる。
            step(min)
        } else {
            let (value, min, max) = (f64::from(value), f64::from(min), f64::from(max));
            ((value - min) / (max - min)).clamp(0.0, 1.0) as f32
        }
    };
    Some(match material_type {
        MatSpecLuminanceClipUnorm | MatSpecPowerClipUnorm if value < clip => 0.0,
        MatSpecLuminanceCmpGreaterEqual | MatSpecPowerCmpGreaterEqual => step(min),
        _ => normalized(),
    })
}

/// 画像の合成の方法を表す、`model_material.hlsl`の番号。
#[derive(Debug, Clone, Copy, PartialEq)]
enum BlendCode {
    None = 0,
    Translucent = 1,
    Additive = 2,
    Modulate = 3,
    Modulate2 = 4,
}

impl From<LayerBlendType> for BlendCode {
    fn from(blend_type: LayerBlendType) -> Self {
        match blend_type {
            LayerBlendType::Translucent => Self::Translucent,
            LayerBlendType::Additive => Self::Additive,
            LayerBlendType::Modulate => Self::Modulate,
            LayerBlendType::Modulate2 => Self::Modulate2,
        }
    }
}

impl From<MaterialBlendType> for BlendCode {
    fn from(blend_type: MaterialBlendType) -> Self {
        match blend_type {
            MaterialBlendType::Translucent => Self::Translucent,
            MaterialBlendType::Additive => Self::Additive,
            MaterialBlendType::Modulate => Self::Modulate,
            MaterialBlendType::None => Self::None,
        }
    }
}

/// 材質の画像を集めるもの。
pub(super) struct MapSource<'a> {
    pub(super) graphics: &'a Graphics,
    pub(super) textures: &'a [ModelTextureSource<'a>],
    /// モデルの設定で、すべてのテクスチャに使う補間の方法。`None`なら、テクスチャごとの方法を使う。
    pub(super) filter_mode: Option<DrawMode>,
    pub(super) max_anisotropy: u8,
}

/// 面の色を、どこまで計算するか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MapUse {
    /// ライトを使った色。
    Lit,
    /// ライトを使わない色か、影。2枚目のディフューズマップだけを使う。
    Unlit,
    /// 法線と位置。
    Normal,
}

impl MapSource<'_> {
    /// `index`番目のテクスチャの画像。画像がなければ`None`。
    pub(super) fn image(&self, index: usize) -> Result<Option<MapImage>, Error> {
        let ModelTextureSource { info, graph, .. } = &self.textures[index];
        let Some(graph) = graph else {
            return Ok(None);
        };
        let texture = &graph.resource().texture;
        texture.check_drawable(self.graphics)?;
        let draw_mode = self
            .filter_mode
            .unwrap_or_else(|| filter_draw_mode(info.filter_mode));
        Ok(Some(MapImage {
            view: texture.gpu()?.view.clone(),
            sampler: SamplerKey {
                draw_mode,
                max_anisotropy: match draw_mode {
                    DrawMode::Anisotropic => self.max_anisotropy,
                    DrawMode::Nearest | DrawMode::Bilinear => 1,
                },
                address: [info.address_mode_u, info.address_mode_v].map(to_texture_address_mode),
                largest_mip_map: false,
            },
            is_opaque: texture.transparency.is_none(),
        }))
    }

    /// `layers`の`number`枚目(0から)の画像と、合成の方法。
    pub(super) fn layer(
        &self,
        layers: &[MaterialLayer],
        number: usize,
    ) -> Result<Option<(MapImage, LayerBlendType)>, Error> {
        let Some(layer) = layers.get(number) else {
            return Ok(None);
        };
        let image = self.map(layer.texture)?;
        Ok(image.map(|image| (image, layer.blend_type)))
    }

    fn map(&self, texture: Option<usize>) -> Result<Option<MapImage>, Error> {
        texture.map_or(Ok(None), |index| self.image(index))
    }

    /// 白で代用すると意味が変わる画像。読めなかった画像は、ないものとして扱う。
    fn readable_map(&self, texture: Option<usize>) -> Result<Option<MapImage>, Error> {
        self.map(texture.filter(|&index| !self.textures[index].is_missing))
    }

    /// グラデーションの画像。`default`は、ライブラリが持つ画像を使うときの画像。
    pub(super) fn grad(
        &self,
        texture: GradTexture,
        default: impl FnOnce(GradTexture) -> Result<MapImage, Error>,
    ) -> Result<MapImage, Error> {
        if let GradTexture::Texture(index) = texture
            && let Some(image) = self.image(index)?
        {
            return Ok(image);
        }
        default(match texture {
            GradTexture::Texture(_) => GradTexture::Default,
            texture => texture,
        })
    }

    pub(super) fn default_grad(&self, texture: GradTexture) -> Result<MapImage, Error> {
        let textures = self.graphics.toon_textures()?;
        Ok(MapImage {
            view: match texture {
                GradTexture::Gradation => &textures.gradation,
                GradTexture::Default | GradTexture::Texture(_) => &textures.steps,
            }
            .clone(),
            sampler: LINEAR_CLAMP,
            is_opaque: true,
        })
    }

    pub(super) fn white(&self) -> MapImage {
        MapImage {
            view: self.graphics.batch.white().clone(),
            sampler: LINEAR_CLAMP,
            is_opaque: true,
        }
    }

    /// 1枚目のディフューズマップのほかに、`material`の描画に使う画像。どれも要らなければ`None`。
    ///
    /// `diffuse`は、1枚目のディフューズマップ。`uses_specular`は、鏡面反射光の色が0でないか。
    pub(super) fn material_maps(
        &self,
        material: &Material,
        map_use: MapUse,
        diffuse: Option<&MapImage>,
        uses_specular: bool,
    ) -> Result<Option<MaterialMaps>, Error> {
        let toon = &material.toon;
        let shading = match toon.material_type {
            MaterialType::Toon if map_use == MapUse::Lit => 1,
            MaterialType::Toon2 if map_use == MapUse::Lit => 2,
            _ => 0,
        };
        // 原典と同じく、トゥーンの材質では、2枚目のディフューズマップを使わない。
        let sub = if is_toon(material) {
            None
        } else {
            self.layer(&material.diffuse_layers, 1)?
        };
        let first_texture =
            |layers: &[MaterialLayer]| layers.first().and_then(|layer| layer.texture);
        let normal = if map_use == MapUse::Unlit {
            None
        } else {
            self.readable_map(first_texture(&material.normal_layers))?
        };
        let is_lit = map_use == MapUse::Lit;
        let specular = if is_lit && uses_specular {
            self.map(first_texture(&material.specular_layers))?
        } else {
            None
        };
        if shading == 0 && sub.is_none() && normal.is_none() && specular.is_none() {
            return Ok(None);
        }

        let default_grad = |texture| self.default_grad(texture);
        let (diffuse_grad, specular_grad) = match shading {
            1 => (
                Some(self.grad(toon.diffuse_grad_texture, default_grad)?),
                Some(self.grad(toon.specular_grad_texture, default_grad)?),
            ),
            // 原典と同じく、ライブラリが持つ画像の代わりに、白を使う。
            2 => {
                let white = |_| Ok(self.white());
                (Some(self.grad(toon.diffuse_grad_texture, white)?), None)
            }
            _ => (None, None),
        };
        let sphere = if shading == 2 {
            self.readable_map(toon.sphere_map_texture)?
        } else {
            None
        };

        let flag = |value: bool| f32::from(u8::from(value));
        let code = |is_used: bool, code: BlendCode| if is_used { code as u8 } else { 0 }.into();
        let (sub, sub_blend) = sub.map_or((None, BlendCode::None), |(image, blend_type)| {
            (Some(image), blend_type.into())
        });
        let is_opaque = |image: Option<&MapImage>| flag(image.is_none_or(|image| image.is_opaque));
        let constants = [
            [
                f32::from(shading as u8),
                flag(normal.is_some()),
                code(sub.is_some(), sub_blend),
                code(sphere.is_some(), toon.sphere_map_blend_type.into()),
            ],
            [
                code(shading == 1, toon.diffuse_grad_blend_type.into()),
                // 鏡面反射光がなければ、半透明の合成で、黒を重ねないようにする。
                code(
                    shading == 1 && uses_specular,
                    toon.specular_grad_blend_type.into(),
                ),
                flag(specular.is_some()),
                is_opaque(diffuse),
            ],
            [
                is_opaque(sub.as_ref()),
                is_opaque(diffuse_grad.as_ref()),
                is_opaque(specular_grad.as_ref()),
                is_opaque(sphere.as_ref()),
            ],
            [is_opaque(specular.as_ref()), 0.0, 0.0, 0.0],
        ];
        // グラデーションは、0から1の範囲だけを、端の色を混ぜずに読む。
        let clamped = |image: Option<MapImage>| {
            image.map(|image| MapImage {
                sampler: SamplerKey {
                    address: LINEAR_CLAMP.address,
                    ..image.sampler
                },
                ..image
            })
        };
        let images: [Option<MapImage>; MATERIAL_MAP_NUM] = [
            normal,
            specular,
            clamped(diffuse_grad),
            clamped(specular_grad),
            sphere,
            sub,
        ];
        Ok(Some(MaterialMaps {
            constants,
            textures: images.map(|image| {
                let MapImage { view, sampler, .. } = image.unwrap_or_else(|| self.white());
                (view, sampler)
            }),
        }))
    }
}
