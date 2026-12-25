//! モデルの材質の情報と設定。

use std::cell::Ref;

use dxrust_core::{ColorF, Error as CoreError};
use dxrust_model::{
    AlphaTest,
    GradTexture,
    LayerBlendType,
    Material,
    MaterialBlendType,
    MaterialLayer,
    MaterialType,
};

use super::{Model, draw::check_index};
use crate::{
    BlendMode,
    CmpType,
    Dx,
    Error,
    graphics::{
        MaterialExtra,
        blend_mode,
        check_color,
        check_finite,
        cmp_type,
        to_compare_function,
        to_draw_blend_mode,
    },
};

/// ファイルに記録された色を収める範囲。`check_color`の範囲と同じ。
const COLOR_LIMIT: f32 = 1_000_000.0;

/// モデルのすべての材質の現在の値。原典の`MV1_MATERIAL`の並びに当たる。
///
/// 描く順を決める`dxrust-model`の関数に`Material`の並びを渡すため、2つに分ける。
pub(super) struct MaterialStates {
    pub(super) materials: Vec<Material>,
    /// `materials`と同じ順に並ぶ。
    pub(super) extras: Vec<MaterialExtra>,
}

impl MaterialStates {
    /// `materials`は、読み込んだ材質。計算できない色は、計算できる範囲に収める。
    pub(super) fn new(materials: &[Material]) -> Self {
        Self {
            materials: materials.iter().map(sanitized).collect(),
            extras: vec![MaterialExtra::default(); materials.len()],
        }
    }
}

fn sanitized(material: &Material) -> Material {
    let mut material = material.clone();
    let clamp = |value: f32, min| {
        if value.is_nan() {
            0.0
        } else {
            value.clamp(min, COLOR_LIMIT)
        }
    };
    for color in [
        &mut material.diffuse,
        &mut material.ambient,
        &mut material.specular,
        &mut material.emissive,
        &mut material.toon.outline_color,
    ] {
        let ColorF { r, g, b, a } = *color;
        let [r, g, b, a] = [r, g, b, a].map(|value| clamp(value, -COLOR_LIMIT));
        *color = ColorF::new(r, g, b, a);
    }
    if !(material.power.is_finite() && material.power >= 0.0) {
        material.power = clamp(material.power, 0.0);
    }
    material
}

/// モデルの材質の種類です。DxLibの`DX_MATERIAL_TYPE_…`と、`MV1SetMaterialTypeParam`に渡す値に当たります。
///
/// 名前が`MatSpec`で始まる種類は、色の代わりに、材質の鏡面反射光の値を、黒(0.0)から白(1.0)の灰色で描きます。
/// 画面の効果などで、材質の値を画像として使うときのものです。ライト、フォグ、不透明度の倍率は使いません。
/// アルファはディフューズマップのもので、アルファテストと合成の方法は、ほかの種類と同じように働きます。
/// 輪郭線は描きません。
///
/// `Luminance`は、鏡面反射光の色の輝度(`0.299 * 赤 + 0.587 * 緑 + 0.114 * 青`)、`Power`は、鏡面反射光の鋭さを使います。
/// 色には、[`Dx::set_model_specular_color_scale`]の倍率を掛けます。頂点の色は使いません。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ModelMaterialType {
    /// 普通の材質。
    #[default]
    #[doc(alias = "DX_MATERIAL_TYPE_NORMAL")]
    Normal,
    /// 拡散光と鏡面反射光の強さを、グラデーションの画像で色に変える、トゥーンレンダリングの材質。
    #[doc(alias = "DX_MATERIAL_TYPE_TOON")]
    Toon,
    /// MikuMikuDanceに似せた、トゥーンレンダリングの材質。スフィアマップを使えます。
    #[doc(alias = "DX_MATERIAL_TYPE_TOON_2")]
    Toon2,
    /// 輝度の、`min`から`max`までの範囲を、0.0から1.0に変えて描きます。
    #[doc(alias = "DX_MATERIAL_TYPE_MAT_SPEC_LUMINANCE_UNORM")]
    MatSpecLuminanceUnorm {
        /// 0.0になる値。`max`と同じなら、この値以上を1.0にします。
        min: f32,
        /// 1.0になる値。
        max: f32,
    },
    /// [`Self::MatSpecLuminanceUnorm`]と同じですが、輝度が`clip`より小さければ0.0にします。
    #[doc(alias = "DX_MATERIAL_TYPE_MAT_SPEC_LUMINANCE_CLIP_UNORM")]
    MatSpecLuminanceClipUnorm {
        /// 0.0になる値。
        min: f32,
        /// 1.0になる値。
        max: f32,
        /// 0.0にしない値の下限。
        clip: f32,
    },
    /// 輝度が`cmp`以上なら1.0、小さければ0.0にして描きます。
    #[doc(alias = "DX_MATERIAL_TYPE_MAT_SPEC_LUMINANCE_CMP_GREATEREQUAL")]
    MatSpecLuminanceCmpGreaterEqual {
        /// 比べる値。
        cmp: f32,
    },
    /// 鋭さの、`min`から`max`までの範囲を、0.0から1.0に変えて描きます。
    #[doc(alias = "DX_MATERIAL_TYPE_MAT_SPEC_POWER_UNORM")]
    MatSpecPowerUnorm {
        /// 0.0になる値。`max`と同じなら、この値以上を1.0にします。
        min: f32,
        /// 1.0になる値。
        max: f32,
    },
    /// [`Self::MatSpecPowerUnorm`]と同じですが、鋭さが`clip`より小さければ0.0にします。
    #[doc(alias = "DX_MATERIAL_TYPE_MAT_SPEC_POWER_CLIP_UNORM")]
    MatSpecPowerClipUnorm {
        /// 0.0になる値。
        min: f32,
        /// 1.0になる値。
        max: f32,
        /// 0.0にしない値の下限。
        clip: f32,
    },
    /// 鋭さが`cmp`以上なら1.0、小さければ0.0にして描きます。
    #[doc(alias = "DX_MATERIAL_TYPE_MAT_SPEC_POWER_CMP_GREATEREQUAL")]
    MatSpecPowerCmpGreaterEqual {
        /// 比べる値。
        cmp: f32,
    },
}

impl ModelMaterialType {
    fn new(material_type: MaterialType, [min, max, clip]: [f32; 3]) -> Self {
        match material_type {
            MaterialType::Normal => Self::Normal,
            MaterialType::Toon => Self::Toon,
            MaterialType::Toon2 => Self::Toon2,
            MaterialType::MatSpecLuminanceUnorm => Self::MatSpecLuminanceUnorm { min, max },
            MaterialType::MatSpecLuminanceClipUnorm => {
                Self::MatSpecLuminanceClipUnorm { min, max, clip }
            }
            MaterialType::MatSpecLuminanceCmpGreaterEqual => {
                Self::MatSpecLuminanceCmpGreaterEqual { cmp: min }
            }
            MaterialType::MatSpecPowerUnorm => Self::MatSpecPowerUnorm { min, max },
            MaterialType::MatSpecPowerClipUnorm => Self::MatSpecPowerClipUnorm { min, max, clip },
            MaterialType::MatSpecPowerCmpGreaterEqual => {
                Self::MatSpecPowerCmpGreaterEqual { cmp: min }
            }
        }
    }

    /// 材質に記録する種類と値。
    fn to_parts(self) -> (MaterialType, [f32; 3]) {
        match self {
            Self::Normal => (MaterialType::Normal, [0.0; 3]),
            Self::Toon => (MaterialType::Toon, [0.0; 3]),
            Self::Toon2 => (MaterialType::Toon2, [0.0; 3]),
            Self::MatSpecLuminanceUnorm { min, max } => {
                (MaterialType::MatSpecLuminanceUnorm, [min, max, 0.0])
            }
            Self::MatSpecLuminanceClipUnorm { min, max, clip } => {
                (MaterialType::MatSpecLuminanceClipUnorm, [min, max, clip])
            }
            Self::MatSpecLuminanceCmpGreaterEqual { cmp } => (
                MaterialType::MatSpecLuminanceCmpGreaterEqual,
                [cmp, 0.0, 0.0],
            ),
            Self::MatSpecPowerUnorm { min, max } => {
                (MaterialType::MatSpecPowerUnorm, [min, max, 0.0])
            }
            Self::MatSpecPowerClipUnorm { min, max, clip } => {
                (MaterialType::MatSpecPowerClipUnorm, [min, max, clip])
            }
            Self::MatSpecPowerCmpGreaterEqual { cmp } => {
                (MaterialType::MatSpecPowerCmpGreaterEqual, [cmp, 0.0, 0.0])
            }
        }
    }
}

const MATERIAL_INDEX: &str = "material_index";

/// 材質の現在の値への参照。
struct MaterialMut<'a> {
    material: &'a mut Material,
    extra: &'a mut MaterialExtra,
}

/// `layers`の`number`枚目(0から)の画像を設定する。前の層がなければ、画像のない層を加える。
///
/// `None`なら、その層を取り除く。後に層があれば、画像だけを取り除く。
fn set_layer(layers: &mut Vec<MaterialLayer>, number: usize, texture: Option<usize>) {
    match texture {
        Some(_) => {
            let empty = MaterialLayer {
                texture: None,
                blend_type: LayerBlendType::Translucent,
            };
            if layers.len() <= number {
                layers.resize(number + 1, empty);
            }
            layers[number].texture = texture;
        }
        None if layers.len() == number + 1 => {
            layers.pop();
        }
        None => {
            if let Some(layer) = layers.get_mut(number) {
                layer.texture = None;
            }
        }
    }
}

fn layer_texture(layers: &[MaterialLayer], number: usize) -> Option<usize> {
    layers.get(number)?.texture
}

/// 輪郭線の太さが、0以上の有限の値かを確かめる。
fn check_outline_width(width: f32) -> Result<(), CoreError> {
    if width.is_finite() && width >= 0.0 {
        return Ok(());
    }
    let reason = "0以上の有限の値にしてください";
    Err(CoreError::invalid_argument("width", reason))
}

impl Dx {
    /// `material_index`番目の材質の現在の値を返す。
    fn model_material<'a>(
        &'a self,
        model: &'a Model,
        material_index: usize,
    ) -> Result<Ref<'a, Material>, Error> {
        let states = model.0.get(self.enter())?.materials.borrow();
        check_index(MATERIAL_INDEX, material_index, states.materials.len())?;
        Ok(Ref::map(states, |states| &states.materials[material_index]))
    }

    fn model_material_extra(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<MaterialExtra, Error> {
        let states = model.0.get(self.enter())?.materials.borrow();
        check_index(MATERIAL_INDEX, material_index, states.extras.len())?;
        Ok(states.extras[material_index])
    }

    /// `material_index`番目(`None`なら、すべて)の材質を変える。
    fn update_model_material(
        &self,
        model: &Model,
        material_index: Option<usize>,
        mut update: impl FnMut(MaterialMut<'_>),
    ) -> Result<(), Error> {
        let mut states = model.0.get(self.enter())?.materials.borrow_mut();
        let MaterialStates { materials, extras } = &mut *states;
        let range = match material_index {
            Some(index) => {
                check_index(MATERIAL_INDEX, index, materials.len())?;
                index..index + 1
            }
            None => 0..materials.len(),
        };
        for (material, extra) in materials[range.clone()].iter_mut().zip(&mut extras[range]) {
            update(MaterialMut { material, extra });
        }
        Ok(())
    }

    /// 番号の表すテクスチャが、`model`にあるかを確かめる。
    fn check_model_texture_index(
        &self,
        model: &Model,
        texture: Option<usize>,
    ) -> Result<(), Error> {
        let len = self.model_texture_num(model)?;
        texture.map_or(Ok(()), |index| check_index("texture_index", index, len))?;
        Ok(())
    }

    fn set_model_material_layer(
        &self,
        model: &Model,
        material_index: usize,
        texture_index: Option<usize>,
        number: usize,
        mut layers: impl FnMut(&mut Material) -> &mut Vec<MaterialLayer>,
    ) -> Result<(), Error> {
        self.check_model_texture_index(model, texture_index)?;
        self.update_model_material(model, Some(material_index), |state| {
            set_layer(layers(state.material), number, texture_index);
        })
    }

    fn set_model_material_types(
        &self,
        model: &Model,
        material_index: Option<usize>,
        material_type: ModelMaterialType,
    ) -> Result<(), Error> {
        let (material_type, type_params) = material_type.to_parts();
        check_finite("material_type", type_params)?;
        self.update_model_material(model, material_index, |state| {
            state.material.toon.material_type = material_type;
            state.extra.type_params = type_params;
        })
    }

    fn set_model_material_draw_blend_modes(
        &self,
        model: &Model,
        material_index: Option<usize>,
        blend_mode: BlendMode,
        param: u8,
    ) -> Result<(), Error> {
        let Some(mode) = to_draw_blend_mode(blend_mode) else {
            let reason = "`BlendMode::Custom`は、材質には使えません";
            return Err(CoreError::invalid_argument("blend_mode", reason).into());
        };
        self.update_model_material(model, material_index, |MaterialMut { material, .. }| {
            material.draw_blend_mode = mode;
            material.draw_blend_param = param.into();
        })
    }

    fn set_model_material_draw_alpha_tests(
        &self,
        model: &Model,
        material_index: Option<usize>,
        alpha_test: Option<(CmpType, u8)>,
    ) -> Result<(), Error> {
        let alpha_test = alpha_test.map(|(cmp_type, reference)| AlphaTest {
            function: to_compare_function(cmp_type),
            reference: reference.into(),
        });
        self.update_model_material(model, material_index, |state| {
            state.material.alpha_test = alpha_test;
        })
    }
}

/// 3Dモデルの材質を調べる関数と、材質の種類、色、画像を変える関数です。
///
/// 材質は、面の色と画像、光の反射のしかた、描き方の設定をまとめたもので、メッシュごとに1つを使います。番号は0から始まります。
///
/// どの設定も、`model`だけに働きます。同じデータを共有する、[`Dx::duplicate_model`]で作ったモデルには影響しません。
/// 名前が`_all`で終わる関数は、すべての材質を同じ設定にします。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{ColorF, GradTexture, ModelMaterialType};
///
/// let player = dx.load_model("player.mv1")?;
/// // すべての材質を、トゥーンレンダリングで描く。
/// dx.set_model_material_type_all(&player, ModelMaterialType::Toon)?;
/// dx.set_model_material_outline_width_all(&player, 0.2)?;
/// // 名前が「hair」の材質の色を変える。
/// for index in 0..dx.model_material_num(&player)? {
///     if dx.model_material_name(&player, index)? == "hair" {
///         let red = ColorF::new(1.0, 0.2, 0.2, 1.0);
///         dx.set_model_material_diffuse_color(&player, index, red)?;
///         dx.set_model_material_diffuse_grad_texture(&player, index, GradTexture::Gradation)?;
///     }
/// }
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `material_index`番目の材質がないとき: [`CoreError::InvalidArgument`]
///
/// どの関数も、`Error`を返すときは、設定を変えません。
impl Dx {
    /// 材質の数を返します。`MV1GetMaterialNum`に当たります。
    #[doc(alias = "MV1GetMaterialNum")]
    pub fn model_material_num(&self, model: &Model) -> Result<usize, Error> {
        Ok(model
            .0
            .get(self.enter())?
            .materials
            .borrow()
            .materials
            .len())
    }

    /// 材質の名前を返します。`MV1GetMaterialName`に当たります。
    #[doc(alias = "MV1GetMaterialName")]
    pub fn model_material_name(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<String, Error> {
        Ok(self.model_material(model, material_index)?.name.clone())
    }

    /// 材質の種類を設定します。`MV1SetMaterialType`と`MV1SetMaterialTypeParam`に当たります。
    ///
    /// # Errors
    ///
    /// `material_type`が持つ値が無限大か非数のときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetMaterialType")]
    #[doc(alias = "MV1SetMaterialTypeParam")]
    pub fn set_model_material_type(
        &self,
        model: &Model,
        material_index: usize,
        material_type: ModelMaterialType,
    ) -> Result<(), Error> {
        self.set_model_material_types(model, Some(material_index), material_type)
    }

    /// すべての材質の種類を設定します。`MV1SetMaterialTypeAll`と`MV1SetMaterialTypeParamAll`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_model_material_type`]と同じです。
    #[doc(alias = "MV1SetMaterialTypeAll")]
    #[doc(alias = "MV1SetMaterialTypeParamAll")]
    pub fn set_model_material_type_all(
        &self,
        model: &Model,
        material_type: ModelMaterialType,
    ) -> Result<(), Error> {
        self.set_model_material_types(model, None, material_type)
    }

    /// 材質の種類を返します。`MV1GetMaterialType`に当たります。
    #[doc(alias = "MV1GetMaterialType")]
    pub fn model_material_type(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<ModelMaterialType, Error> {
        let extra = self.model_material_extra(model, material_index)?;
        let material_type = self
            .model_material(model, material_index)?
            .toon
            .material_type;
        Ok(ModelMaterialType::new(material_type, extra.type_params))
    }

    /// 材質のディフューズカラー(拡散光の色)を設定します。`MV1SetMaterialDifColor`に当たります。
    ///
    /// アルファは、材質の不透明度です。1.0でなければ、この材質のメッシュを、不透明なメッシュの後に描きます。
    /// 頂点の色を使うメッシュ([`Dx::set_model_use_vertex_diffuse_color`])では、この色を使いません。
    ///
    /// # Errors
    ///
    /// 色の成分が-1000000から1000000までの範囲にないときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetMaterialDifColor")]
    pub fn set_model_material_diffuse_color(
        &self,
        model: &Model,
        material_index: usize,
        color: ColorF,
    ) -> Result<(), Error> {
        let color = check_color("color", color)?;
        self.update_model_material(model, Some(material_index), |state| {
            state.material.diffuse = color;
        })
    }

    /// 材質のディフューズカラーを返します。`MV1GetMaterialDifColor`に当たります。
    #[doc(alias = "MV1GetMaterialDifColor")]
    pub fn model_material_diffuse_color(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<ColorF, Error> {
        Ok(self.model_material(model, material_index)?.diffuse)
    }

    /// 材質のアンビエントカラー(環境光の色)を設定します。`MV1SetMaterialAmbColor`に当たります。
    ///
    /// # Errors
    ///
    /// 色の成分が-1000000から1000000までの範囲にないときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetMaterialAmbColor")]
    pub fn set_model_material_ambient_color(
        &self,
        model: &Model,
        material_index: usize,
        color: ColorF,
    ) -> Result<(), Error> {
        let color = check_color("color", color)?;
        self.update_model_material(model, Some(material_index), |state| {
            state.material.ambient = color;
        })
    }

    /// 材質のアンビエントカラーを返します。`MV1GetMaterialAmbColor`に当たります。
    #[doc(alias = "MV1GetMaterialAmbColor")]
    pub fn model_material_ambient_color(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<ColorF, Error> {
        Ok(self.model_material(model, material_index)?.ambient)
    }

    /// 材質のスペキュラカラー(鏡面反射光の色)を設定します。`MV1SetMaterialSpcColor`に当たります。
    ///
    /// 光の鋭さは、[`Dx::set_model_material_specular_power`]で設定します。
    /// 頂点の色を使うメッシュ([`Dx::set_model_use_vertex_specular_color`])では、この色を使いません。
    ///
    /// # Errors
    ///
    /// 色の成分が-1000000から1000000までの範囲にないときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetMaterialSpcColor")]
    pub fn set_model_material_specular_color(
        &self,
        model: &Model,
        material_index: usize,
        color: ColorF,
    ) -> Result<(), Error> {
        let color = check_color("color", color)?;
        self.update_model_material(model, Some(material_index), |state| {
            state.material.specular = color;
        })
    }

    /// 材質のスペキュラカラーを返します。`MV1GetMaterialSpcColor`に当たります。
    #[doc(alias = "MV1GetMaterialSpcColor")]
    pub fn model_material_specular_color(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<ColorF, Error> {
        Ok(self.model_material(model, material_index)?.specular)
    }

    /// 材質のエミッシブカラー(自己発光の色)を設定します。`MV1SetMaterialEmiColor`に当たります。
    ///
    /// # Errors
    ///
    /// 色の成分が-1000000から1000000までの範囲にないときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetMaterialEmiColor")]
    pub fn set_model_material_emissive_color(
        &self,
        model: &Model,
        material_index: usize,
        color: ColorF,
    ) -> Result<(), Error> {
        let color = check_color("color", color)?;
        self.update_model_material(model, Some(material_index), |state| {
            state.material.emissive = color;
        })
    }

    /// 材質のエミッシブカラーを返します。`MV1GetMaterialEmiColor`に当たります。
    #[doc(alias = "MV1GetMaterialEmiColor")]
    pub fn model_material_emissive_color(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<ColorF, Error> {
        Ok(self.model_material(model, material_index)?.emissive)
    }

    /// 材質の、鏡面反射光の鋭さを設定します。`MV1SetMaterialSpcPower`に当たります。
    ///
    /// 大きいほど、狭く鋭い光になります。
    ///
    /// # Errors
    ///
    /// `power`が負か無限大か非数のときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetMaterialSpcPower")]
    pub fn set_model_material_specular_power(
        &self,
        model: &Model,
        material_index: usize,
        power: f32,
    ) -> Result<(), Error> {
        if !(power.is_finite() && power >= 0.0) {
            let reason = "0以上の有限の値にしてください";
            return Err(CoreError::invalid_argument("power", reason).into());
        }
        self.update_model_material(model, Some(material_index), |state| {
            state.material.power = power;
        })
    }

    /// 材質の、鏡面反射光の鋭さを返します。`MV1GetMaterialSpcPower`に当たります。
    #[doc(alias = "MV1GetMaterialSpcPower")]
    pub fn model_material_specular_power(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<f32, Error> {
        Ok(self.model_material(model, material_index)?.power)
    }
}

/// 3Dモデルの材質が使う画像の関数です。
///
/// `texture_index`は、モデルのテクスチャの番号です。画像を加えるには、[`Dx::add_model_texture`]か[`Dx::add_model_texture_graph`]を使います。
///
/// 2枚目のディフューズマップ、法線マップ、スペキュラマップの画像は、デバイスの機能レベルが10.0より低いときは使いません。
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `material_index`番目の材質か、`texture_index`番目のテクスチャがないとき: [`CoreError::InvalidArgument`]
impl Dx {
    /// 材質のディフューズマップに使うテクスチャを設定します。`MV1SetMaterialDifMapTexture`に当たります。
    ///
    /// 拡散光と環境光で照らす面の色と、不透明度を決める画像です。`None`なら、使わず、面の色を材質の色だけで決めます。
    #[doc(alias = "MV1SetMaterialDifMapTexture")]
    pub fn set_model_material_diffuse_map_texture(
        &self,
        model: &Model,
        material_index: usize,
        texture_index: Option<usize>,
    ) -> Result<(), Error> {
        self.set_model_material_layer(model, material_index, texture_index, 0, |material| {
            &mut material.diffuse_layers
        })
    }

    /// 材質のディフューズマップに使うテクスチャの番号を返します。`MV1GetMaterialDifMapTexture`に当たります。
    #[doc(alias = "MV1GetMaterialDifMapTexture")]
    pub fn model_material_diffuse_map_texture(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<Option<usize>, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(layer_texture(&material.diffuse_layers, 0))
    }

    /// 材質の2枚目のディフューズマップに使うテクスチャを設定します。`MV1SetMaterialSubDifMapTexture`に当たります。
    ///
    /// 2組目の画像の座標(なければ1組目)で、1枚目に重ねる画像です。重ね方は、モデルのファイルに記録されたもので、
    /// 記録がなければアルファで混ぜます。トゥーンレンダリングの材質では使いません。
    /// `None`なら、使いません。
    #[doc(alias = "MV1SetMaterialSubDifMapTexture")]
    pub fn set_model_material_sub_diffuse_map_texture(
        &self,
        model: &Model,
        material_index: usize,
        texture_index: Option<usize>,
    ) -> Result<(), Error> {
        self.set_model_material_layer(model, material_index, texture_index, 1, |material| {
            &mut material.diffuse_layers
        })
    }

    /// 材質の2枚目のディフューズマップに使うテクスチャの番号を返します。`MV1GetMaterialSubDifMapTexture`に当たります。
    #[doc(alias = "MV1GetMaterialSubDifMapTexture")]
    pub fn model_material_sub_diffuse_map_texture(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<Option<usize>, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(layer_texture(&material.diffuse_layers, 1))
    }

    /// 材質のスペキュラマップに使うテクスチャを設定します。`MV1SetMaterialSpcMapTexture`に当たります。
    ///
    /// 鏡面反射光の色に掛ける画像です。`None`なら、使いません。
    #[doc(alias = "MV1SetMaterialSpcMapTexture")]
    pub fn set_model_material_specular_map_texture(
        &self,
        model: &Model,
        material_index: usize,
        texture_index: Option<usize>,
    ) -> Result<(), Error> {
        self.set_model_material_layer(model, material_index, texture_index, 0, |material| {
            &mut material.specular_layers
        })
    }

    /// 材質のスペキュラマップに使うテクスチャの番号を返します。`MV1GetMaterialSpcMapTexture`に当たります。
    #[doc(alias = "MV1GetMaterialSpcMapTexture")]
    pub fn model_material_specular_map_texture(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<Option<usize>, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(layer_texture(&material.specular_layers, 0))
    }

    /// 材質の法線マップに使うテクスチャを設定します。`MV1SetMaterialNormalMapTexture`に当たります。
    ///
    /// 面の細かい凹凸を、法線の向きで表す画像です。高さの画像を使うには、[`Dx::set_model_texture_bump_image`]で変えます。
    ///
    /// 頂点に接線がなければ、頂点の座標と画像の座標から計算して加えます。
    /// `None`なら、使いません。
    #[doc(alias = "MV1SetMaterialNormalMapTexture")]
    pub fn set_model_material_normal_map_texture(
        &self,
        model: &Model,
        material_index: usize,
        texture_index: Option<usize>,
    ) -> Result<(), Error> {
        self.set_model_material_layer(model, material_index, texture_index, 0, |material| {
            &mut material.normal_layers
        })?;
        if texture_index.is_some() {
            let base = &model.0.get(self.enter())?.base;
            if base.data.borrow_mut().make_missing_tangents() {
                base.buffers.clear();
            }
        }
        Ok(())
    }

    /// 材質の法線マップに使うテクスチャの番号を返します。`MV1GetMaterialNormalMapTexture`に当たります。
    #[doc(alias = "MV1GetMaterialNormalMapTexture")]
    pub fn model_material_normal_map_texture(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<Option<usize>, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(layer_texture(&material.normal_layers, 0))
    }

    /// 材質のエミッシブマップに使うテクスチャを設定します。`MV1SetMaterialEmissiveMapTexture`に当たります。
    ///
    /// 描画には使いません。値を記録し、[`Dx::save_model_to_mv1_file`]で保存するだけです。`None`なら、取り除きます。
    #[doc(alias = "MV1SetMaterialEmissiveMapTexture")]
    pub fn set_model_material_emissive_map_texture(
        &self,
        model: &Model,
        material_index: usize,
        texture_index: Option<usize>,
    ) -> Result<(), Error> {
        self.set_model_material_layer(model, material_index, texture_index, 0, |material| {
            &mut material.emissive_layers
        })
    }

    /// 材質のエミッシブマップに使うテクスチャの番号を返します。`MV1GetMaterialEmissiveMapTexture`に当たります。
    #[doc(alias = "MV1GetMaterialEmissiveMapTexture")]
    pub fn model_material_emissive_map_texture(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<Option<usize>, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(layer_texture(&material.emissive_layers, 0))
    }

    /// 材質のシャイニネスマップ(鏡面反射光の鋭さの画像)に使うテクスチャを設定します。`MV1SetMaterialShininessMapTexture`に当たります。
    ///
    /// 描画には使いません。値を記録し、[`Dx::save_model_to_mv1_file`]で保存するだけです。`None`なら、取り除きます。
    #[doc(alias = "MV1SetMaterialShininessMapTexture")]
    pub fn set_model_material_shininess_map_texture(
        &self,
        model: &Model,
        material_index: usize,
        texture_index: Option<usize>,
    ) -> Result<(), Error> {
        self.set_model_material_layer(model, material_index, texture_index, 0, |material| {
            &mut material.shininess_layers
        })
    }

    /// 材質のシャイニネスマップに使うテクスチャの番号を返します。`MV1GetMaterialShininessMapTexture`に当たります。
    #[doc(alias = "MV1GetMaterialShininessMapTexture")]
    pub fn model_material_shininess_map_texture(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<Option<usize>, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(layer_texture(&material.shininess_layers, 0))
    }

    /// 材質の反射率マップに使うテクスチャを設定します。`MV1SetMaterialReflectionFactorMapTexture`に当たります。
    ///
    /// 描画には使いません。値を記録し、[`Dx::save_model_to_mv1_file`]で保存するだけです。`None`なら、取り除きます。
    #[doc(alias = "MV1SetMaterialReflectionFactorMapTexture")]
    pub fn set_model_material_reflection_factor_map_texture(
        &self,
        model: &Model,
        material_index: usize,
        texture_index: Option<usize>,
    ) -> Result<(), Error> {
        self.set_model_material_layer(model, material_index, texture_index, 0, |material| {
            &mut material.reflection_factor_layers
        })
    }

    /// 材質の反射率マップに使うテクスチャの番号を返します。`MV1GetMaterialReflectionFactorMapTexture`に当たります。
    #[doc(alias = "MV1GetMaterialReflectionFactorMapTexture")]
    pub fn model_material_reflection_factor_map_texture(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<Option<usize>, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(layer_texture(&material.reflection_factor_layers, 0))
    }
}

/// 3Dモデルの材質の、トゥーンレンダリングと輪郭線の関数です。
///
/// グラデーション、スフィアマップ、輪郭線は、種類が[`ModelMaterialType::Toon`]か[`ModelMaterialType::Toon2`]の材質だけで使います。
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `material_index`番目の材質か、画像に指定したテクスチャがないとき: [`CoreError::InvalidArgument`]
impl Dx {
    /// 材質の拡散光のグラデーションに使う画像を設定します。`MV1SetMaterialDifGradTexture`に当たります。
    ///
    /// 光の強さを横の位置(左端が最も暗い)にして画像を読み、面の色と合成します。画像の端の外は使いません。
    /// 種類が[`ModelMaterialType::Toon2`]の材質では、[`GradTexture::Default`]と[`GradTexture::Gradation`]は、
    /// 色を変えない白い画像になります。
    #[doc(alias = "MV1SetMaterialDifGradTexture")]
    pub fn set_model_material_diffuse_grad_texture(
        &self,
        model: &Model,
        material_index: usize,
        texture: GradTexture,
    ) -> Result<(), Error> {
        let index = match texture {
            GradTexture::Texture(index) => Some(index),
            GradTexture::Default | GradTexture::Gradation => None,
        };
        self.check_model_texture_index(model, index)?;
        self.update_model_material(model, Some(material_index), |state| {
            state.material.toon.diffuse_grad_texture = texture;
        })
    }

    /// 材質の拡散光のグラデーションに使う画像を返します。`MV1GetMaterialDifGradTexture`に当たります。
    #[doc(alias = "MV1GetMaterialDifGradTexture")]
    pub fn model_material_diffuse_grad_texture(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<GradTexture, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(material.toon.diffuse_grad_texture)
    }

    /// 材質の鏡面反射光のグラデーションに使う画像を設定します。`MV1SetMaterialSpcGradTexture`に当たります。
    ///
    /// 種類が[`ModelMaterialType::Toon`]の材質だけで使います。光の強さを横の位置(左端が最も暗い)にして画像を読み、面の色と合成します。
    #[doc(alias = "MV1SetMaterialSpcGradTexture")]
    pub fn set_model_material_specular_grad_texture(
        &self,
        model: &Model,
        material_index: usize,
        texture: GradTexture,
    ) -> Result<(), Error> {
        let index = match texture {
            GradTexture::Texture(index) => Some(index),
            GradTexture::Default | GradTexture::Gradation => None,
        };
        self.check_model_texture_index(model, index)?;
        self.update_model_material(model, Some(material_index), |state| {
            state.material.toon.specular_grad_texture = texture;
        })
    }

    /// 材質の鏡面反射光のグラデーションに使う画像を返します。`MV1GetMaterialSpcGradTexture`に当たります。
    #[doc(alias = "MV1GetMaterialSpcGradTexture")]
    pub fn model_material_specular_grad_texture(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<GradTexture, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(material.toon.specular_grad_texture)
    }

    /// 材質のスフィアマップに使うテクスチャを設定します。`MV1SetMaterialSphereMapTexture`に当たります。
    ///
    /// 種類が[`ModelMaterialType::Toon2`]の材質だけで使います。カメラから見た法線の向きで読む、映り込みを表す画像です。
    /// `None`なら、使いません。
    #[doc(alias = "MV1SetMaterialSphereMapTexture")]
    pub fn set_model_material_sphere_map_texture(
        &self,
        model: &Model,
        material_index: usize,
        texture_index: Option<usize>,
    ) -> Result<(), Error> {
        self.check_model_texture_index(model, texture_index)?;
        self.update_model_material(model, Some(material_index), |state| {
            state.material.toon.sphere_map_texture = texture_index;
        })
    }

    /// 材質のスフィアマップに使うテクスチャの番号を返します。`MV1GetMaterialSphereMapTexture`に当たります。
    #[doc(alias = "MV1GetMaterialSphereMapTexture")]
    pub fn model_material_sphere_map_texture(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<Option<usize>, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(material.toon.sphere_map_texture)
    }

    /// 材質の拡散光のグラデーションを合成する方法を設定します。`MV1SetMaterialDifGradBlendType`に当たります。
    #[doc(alias = "MV1SetMaterialDifGradBlendType")]
    pub fn set_model_material_diffuse_grad_blend_type(
        &self,
        model: &Model,
        material_index: usize,
        blend_type: MaterialBlendType,
    ) -> Result<(), Error> {
        self.update_model_material(model, Some(material_index), |state| {
            state.material.toon.diffuse_grad_blend_type = blend_type;
        })
    }

    /// すべての材質の拡散光のグラデーションを合成する方法を設定します。`MV1SetMaterialDifGradBlendTypeAll`に当たります。
    #[doc(alias = "MV1SetMaterialDifGradBlendTypeAll")]
    pub fn set_model_material_diffuse_grad_blend_type_all(
        &self,
        model: &Model,
        blend_type: MaterialBlendType,
    ) -> Result<(), Error> {
        self.update_model_material(model, None, |state| {
            state.material.toon.diffuse_grad_blend_type = blend_type;
        })
    }

    /// 材質の拡散光のグラデーションを合成する方法を返します。`MV1GetMaterialDifGradBlendType`に当たります。
    #[doc(alias = "MV1GetMaterialDifGradBlendType")]
    pub fn model_material_diffuse_grad_blend_type(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<MaterialBlendType, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(material.toon.diffuse_grad_blend_type)
    }

    /// 材質の鏡面反射光のグラデーションを合成する方法を設定します。`MV1SetMaterialSpcGradBlendType`に当たります。
    #[doc(alias = "MV1SetMaterialSpcGradBlendType")]
    pub fn set_model_material_specular_grad_blend_type(
        &self,
        model: &Model,
        material_index: usize,
        blend_type: MaterialBlendType,
    ) -> Result<(), Error> {
        self.update_model_material(model, Some(material_index), |state| {
            state.material.toon.specular_grad_blend_type = blend_type;
        })
    }

    /// すべての材質の鏡面反射光のグラデーションを合成する方法を設定します。`MV1SetMaterialSpcGradBlendTypeAll`に当たります。
    #[doc(alias = "MV1SetMaterialSpcGradBlendTypeAll")]
    pub fn set_model_material_specular_grad_blend_type_all(
        &self,
        model: &Model,
        blend_type: MaterialBlendType,
    ) -> Result<(), Error> {
        self.update_model_material(model, None, |state| {
            state.material.toon.specular_grad_blend_type = blend_type;
        })
    }

    /// 材質の鏡面反射光のグラデーションを合成する方法を返します。`MV1GetMaterialSpcGradBlendType`に当たります。
    #[doc(alias = "MV1GetMaterialSpcGradBlendType")]
    pub fn model_material_specular_grad_blend_type(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<MaterialBlendType, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(material.toon.specular_grad_blend_type)
    }

    /// 材質のスフィアマップを合成する方法を設定します。`MV1SetMaterialSphereMapBlendType`に当たります。
    #[doc(alias = "MV1SetMaterialSphereMapBlendType")]
    pub fn set_model_material_sphere_map_blend_type(
        &self,
        model: &Model,
        material_index: usize,
        blend_type: MaterialBlendType,
    ) -> Result<(), Error> {
        self.update_model_material(model, Some(material_index), |state| {
            state.material.toon.sphere_map_blend_type = blend_type;
        })
    }

    /// すべての材質のスフィアマップを合成する方法を設定します。`MV1SetMaterialSphereMapBlendTypeAll`に当たります。
    #[doc(alias = "MV1SetMaterialSphereMapBlendTypeAll")]
    pub fn set_model_material_sphere_map_blend_type_all(
        &self,
        model: &Model,
        blend_type: MaterialBlendType,
    ) -> Result<(), Error> {
        self.update_model_material(model, None, |state| {
            state.material.toon.sphere_map_blend_type = blend_type;
        })
    }

    /// 材質のスフィアマップを合成する方法を返します。`MV1GetMaterialSphereMapBlendType`に当たります。
    #[doc(alias = "MV1GetMaterialSphereMapBlendType")]
    pub fn model_material_sphere_map_blend_type(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<MaterialBlendType, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(material.toon.sphere_map_blend_type)
    }

    /// 材質の輪郭線の太さを設定します。`MV1SetMaterialOutLineWidth`に当たります。
    ///
    /// モデルの座標での太さです。遠くでも細くなりすぎないように、画面では[`Dx::set_model_material_outline_dot_width`]より細くなりません。
    /// どちらの太さも0なら、輪郭線を描きません。
    ///
    /// # Errors
    ///
    /// `width`が負か無限大か非数のときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetMaterialOutLineWidth")]
    pub fn set_model_material_outline_width(
        &self,
        model: &Model,
        material_index: usize,
        width: f32,
    ) -> Result<(), Error> {
        check_outline_width(width)?;
        self.update_model_material(model, Some(material_index), |state| {
            state.material.toon.outline_width = width;
        })
    }

    /// すべての材質の輪郭線の太さを設定します。`MV1SetMaterialOutLineWidthAll`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_model_material_outline_width`]と同じです。
    #[doc(alias = "MV1SetMaterialOutLineWidthAll")]
    pub fn set_model_material_outline_width_all(
        &self,
        model: &Model,
        width: f32,
    ) -> Result<(), Error> {
        check_outline_width(width)?;
        self.update_model_material(model, None, |state| {
            state.material.toon.outline_width = width;
        })
    }

    /// 材質の輪郭線の太さを返します。`MV1GetMaterialOutLineWidth`に当たります。
    #[doc(alias = "MV1GetMaterialOutLineWidth")]
    pub fn model_material_outline_width(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<f32, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(material.toon.outline_width)
    }

    /// 材質の輪郭線の、画面での太さの下限を設定します。`MV1SetMaterialOutLineDotWidth`に当たります。
    ///
    /// 単位は画素です。0なら、既定の太さにします。
    ///
    /// # Errors
    ///
    /// `width`が負か無限大か非数のときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetMaterialOutLineDotWidth")]
    pub fn set_model_material_outline_dot_width(
        &self,
        model: &Model,
        material_index: usize,
        width: f32,
    ) -> Result<(), Error> {
        check_outline_width(width)?;
        self.update_model_material(model, Some(material_index), |state| {
            state.material.toon.outline_dot_width = width;
        })
    }

    /// すべての材質の輪郭線の、画面での太さの下限を設定します。`MV1SetMaterialOutLineDotWidthAll`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_model_material_outline_dot_width`]と同じです。
    #[doc(alias = "MV1SetMaterialOutLineDotWidthAll")]
    pub fn set_model_material_outline_dot_width_all(
        &self,
        model: &Model,
        width: f32,
    ) -> Result<(), Error> {
        check_outline_width(width)?;
        self.update_model_material(model, None, |state| {
            state.material.toon.outline_dot_width = width;
        })
    }

    /// 材質の輪郭線の、画面での太さの下限を返します。`MV1GetMaterialOutLineDotWidth`に当たります。
    #[doc(alias = "MV1GetMaterialOutLineDotWidth")]
    pub fn model_material_outline_dot_width(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<f32, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(material.toon.outline_dot_width)
    }

    /// 材質の輪郭線の色を設定します。`MV1SetMaterialOutLineColor`に当たります。
    ///
    /// アルファは使いません。
    ///
    /// # Errors
    ///
    /// 色の成分が-1000000から1000000までの範囲にないときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetMaterialOutLineColor")]
    pub fn set_model_material_outline_color(
        &self,
        model: &Model,
        material_index: usize,
        color: ColorF,
    ) -> Result<(), Error> {
        let color = check_color("color", color)?;
        self.update_model_material(model, Some(material_index), |state| {
            state.material.toon.outline_color = color;
        })
    }

    /// すべての材質の輪郭線の色を設定します。`MV1SetMaterialOutLineColorAll`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_model_material_outline_color`]と同じです。
    #[doc(alias = "MV1SetMaterialOutLineColorAll")]
    pub fn set_model_material_outline_color_all(
        &self,
        model: &Model,
        color: ColorF,
    ) -> Result<(), Error> {
        let color = check_color("color", color)?;
        self.update_model_material(model, None, |state| {
            state.material.toon.outline_color = color;
        })
    }

    /// 材質の輪郭線の色を返します。`MV1GetMaterialOutLineColor`に当たります。
    #[doc(alias = "MV1GetMaterialOutLineColor")]
    pub fn model_material_outline_color(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<ColorF, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(material.toon.outline_color)
    }
}

/// 3Dモデルの材質ごとの、描画先との合成の設定の関数です。
///
/// 輪郭線にも、同じ設定を使います。
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - `material_index`番目の材質がないとき: [`CoreError::InvalidArgument`]
impl Dx {
    /// 描画する色と描画先の色を混ぜる方法と、不透明度を設定します。
    /// `MV1SetMaterialDrawBlendMode`と`MV1SetMaterialDrawBlendParam`に当たります。
    ///
    /// `param`は、不透明度の倍率です。255で元のまま、0で透明になります。[`Dx::set_draw_blend_mode`]と違い、
    /// [`BlendMode::NoBlend`]でもアルファに掛けますが、`NoBlend`では、アルファは色に影響しません。
    /// `blend_mode`が[`BlendMode::Alpha`]でないか、`param`が255でない材質のメッシュは、不透明なメッシュの後に描きます。
    /// [`Dx::set_model_mesh_draw_blend_mode`]と[`Dx::set_model_mesh_draw_blend_param`]の設定があるメッシュでは、そちらを使います。
    ///
    /// # Errors
    ///
    /// `blend_mode`が[`BlendMode::Custom`]のときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1SetMaterialDrawBlendMode")]
    #[doc(alias = "MV1SetMaterialDrawBlendParam")]
    pub fn set_model_material_draw_blend_mode(
        &self,
        model: &Model,
        material_index: usize,
        blend_mode: BlendMode,
        param: u8,
    ) -> Result<(), Error> {
        self.set_model_material_draw_blend_modes(model, Some(material_index), blend_mode, param)
    }

    /// すべての材質の、描画する色と描画先の色を混ぜる方法と、不透明度を設定します。
    /// `MV1SetMaterialDrawBlendModeAll`と`MV1SetMaterialDrawBlendParamAll`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_model_material_draw_blend_mode`]と同じです。
    #[doc(alias = "MV1SetMaterialDrawBlendModeAll")]
    #[doc(alias = "MV1SetMaterialDrawBlendParamAll")]
    pub fn set_model_material_draw_blend_mode_all(
        &self,
        model: &Model,
        blend_mode: BlendMode,
        param: u8,
    ) -> Result<(), Error> {
        self.set_model_material_draw_blend_modes(model, None, blend_mode, param)
    }

    /// 描画する色と描画先の色を混ぜる方法と、不透明度を返します。
    /// `MV1GetMaterialDrawBlendMode`と`MV1GetMaterialDrawBlendParam`に当たります。
    ///
    /// ファイルに記録された方法のうち、描けないもの(XORなど)は、描画に使う[`BlendMode::Alpha`]にします。
    /// 記録された不透明度は、0から255の範囲に収めます。
    #[doc(alias = "MV1GetMaterialDrawBlendMode")]
    #[doc(alias = "MV1GetMaterialDrawBlendParam")]
    pub fn model_material_draw_blend_mode(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<(BlendMode, u8), Error> {
        let material = self.model_material(model, material_index)?;
        let param = material.draw_blend_param.clamp(0, 255) as u8;
        Ok((blend_mode(material.draw_blend_mode), param))
    }

    /// アルファによって画素を描くかを決める方法を、比べ方と基準の値で設定します。
    /// `MV1SetMaterialDrawAlphaTest`に当たります。`None`なら、必ず描きます。
    #[doc(alias = "MV1SetMaterialDrawAlphaTest")]
    pub fn set_model_material_draw_alpha_test(
        &self,
        model: &Model,
        material_index: usize,
        alpha_test: Option<(CmpType, u8)>,
    ) -> Result<(), Error> {
        self.set_model_material_draw_alpha_tests(model, Some(material_index), alpha_test)
    }

    /// すべての材質の、アルファによって画素を描くかを決める方法を設定します。
    /// `MV1SetMaterialDrawAlphaTestAll`に当たります。
    #[doc(alias = "MV1SetMaterialDrawAlphaTestAll")]
    pub fn set_model_material_draw_alpha_test_all(
        &self,
        model: &Model,
        alpha_test: Option<(CmpType, u8)>,
    ) -> Result<(), Error> {
        self.set_model_material_draw_alpha_tests(model, None, alpha_test)
    }

    /// アルファによって画素を描くかを決める方法を返します。`MV1GetMaterialDrawAlphaTestEnable`、
    /// `MV1GetMaterialDrawAlphaTestMode`、`MV1GetMaterialDrawAlphaTestParam`に当たります。
    ///
    /// ファイルに記録された基準の値は、0から255の範囲に収めます。
    #[doc(alias = "MV1GetMaterialDrawAlphaTestEnable")]
    #[doc(alias = "MV1GetMaterialDrawAlphaTestMode")]
    #[doc(alias = "MV1GetMaterialDrawAlphaTestParam")]
    pub fn model_material_draw_alpha_test(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<Option<(CmpType, u8)>, Error> {
        let material = self.model_material(model, material_index)?;
        Ok(material.alpha_test.map(|test| {
            let reference = test.reference.clamp(0, 255) as u8;
            (cmp_type(test.function), reference)
        }))
    }

    /// 描画する色に足す値を設定します。`MV1SetMaterialDrawAddColor`に当たります。
    ///
    /// 255で、最大の明るさを足します。負の値では暗くなります。既定値はすべて0です。ライトとフォグを計算した後の色に足します。
    /// 名前が`MatSpec`で始まる種類([`ModelMaterialType`])の材質の面では使いません。
    #[doc(alias = "MV1SetMaterialDrawAddColor")]
    pub fn set_model_material_draw_add_color(
        &self,
        model: &Model,
        material_index: usize,
        red: i32,
        green: i32,
        blue: i32,
    ) -> Result<(), Error> {
        self.update_model_material(model, Some(material_index), |state| {
            state.extra.add_color = [red, green, blue];
        })
    }

    /// すべての材質の、描画する色に足す値を設定します。`MV1SetMaterialDrawAddColorAll`に当たります。
    #[doc(alias = "MV1SetMaterialDrawAddColorAll")]
    pub fn set_model_material_draw_add_color_all(
        &self,
        model: &Model,
        red: i32,
        green: i32,
        blue: i32,
    ) -> Result<(), Error> {
        self.update_model_material(model, None, |state| {
            state.extra.add_color = [red, green, blue];
        })
    }

    /// 描画する色に足す値を、赤、緑、青の順で返します。`MV1GetMaterialDrawAddColor`に当たります。
    #[doc(alias = "MV1GetMaterialDrawAddColor")]
    pub fn model_material_draw_add_color(
        &self,
        model: &Model,
        material_index: usize,
    ) -> Result<(i32, i32, i32), Error> {
        let extra = self.model_material_extra(model, material_index)?;
        Ok(extra.add_color.into())
    }
}
