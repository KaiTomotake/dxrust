//! モデルのシェイプ(頂点の変形)の情報と設定。

use std::{cell::Ref, collections::HashMap, rc::Rc};

use dxrust_model::{ModelData, Shape, ShapeOffset, ShapeRate, ShapeRateType};

use super::{Model, ModelResource, draw::check_index};
use crate::{
    Dx,
    Error,
    graphics::{ModelBuffers, check_finite},
};

/// モデルごとの、シェイプの設定。
pub(super) struct ModelShapes {
    /// シェイプを使って描くか。
    is_used: bool,
    settings: Vec<ShapeRate>,
    /// 最後に描いたときの変形。
    deformed: Rc<DeformedMeshes>,
}

/// シェイプで変形した頂点。
#[derive(Default)]
pub(super) struct DeformedMeshes {
    /// 変形に使った、シェイプごとの強さ。シェイプを使わないなら空。
    rates: Vec<f64>,
    /// 元の頂点の、`ModelBuffers::generation`の値。
    generation: u64,
    /// メッシュの番号ごとの、頂点の変化。変形しないメッシュは含まない。
    pub(super) offsets: HashMap<usize, Vec<ShapeOffset>>,
    pub(super) buffers: ModelBuffers,
}

impl ModelShapes {
    pub(super) fn new(shape_num: usize) -> Self {
        Self {
            is_used: true,
            settings: vec![ShapeRate::default(); shape_num],
            deformed: Rc::default(),
        }
    }

    /// 変形した頂点と、そのバッファを手放す。
    pub(super) fn release_buffers(&mut self) {
        self.deformed = Rc::default();
    }
}

impl ModelResource {
    /// 現在の設定とアニメーションで変形した頂点。`data`は`self.base.data`の内容。
    pub(super) fn deformed_meshes(&self, data: &ModelData) -> Rc<DeformedMeshes> {
        let shapes = &mut *self.shapes.borrow_mut();
        let rates = if shapes.is_used && !shapes.settings.is_empty() {
            let settings = shapes.settings.iter().enumerate();
            self.animation.borrow().with_anims(|anims| {
                settings
                    .map(|(shape, &setting)| data.shape_apply_rate(shape, setting, anims))
                    .collect()
            })
        } else {
            Vec::new()
        };
        let generation = self.base.buffers.generation();
        // 壊れたファイルの非数でも、毎回作り直さないように、ビットで比べる。
        let is_same_rate = |(a, b): (&f64, &f64)| a.to_bits() == b.to_bits();
        let is_same = shapes.deformed.rates.len() == rates.len()
            && shapes.deformed.rates.iter().zip(&rates).all(is_same_rate);
        if !is_same || shapes.deformed.generation != generation {
            shapes.deformed = Rc::new(DeformedMeshes {
                offsets: data.shape_offsets(&rates),
                rates,
                generation,
                buffers: ModelBuffers::default(),
            });
        }
        Rc::clone(&shapes.deformed)
    }
}

const SHAPE_INDEX: &str = "shape_index";

impl Dx {
    /// `shape_index`番目のシェイプがあることを確かめて、モデルの資源とシェイプを返す。
    fn model_shape<'a>(
        &'a self,
        model: &'a Model,
        shape_index: usize,
    ) -> Result<(&'a ModelResource, Ref<'a, Shape>), Error> {
        let resource = model.0.get(self.enter())?;
        let data = resource.base.data.borrow();
        check_index(SHAPE_INDEX, shape_index, data.shapes().len())?;
        let shape = Ref::map(data, |data| &data.shapes()[shape_index]);
        Ok((resource, shape))
    }
}

/// 3Dモデルのシェイプの関数です。
///
/// シェイプは、メッシュの頂点を動かして形を変えるためのデータです。表情を変えるときなどに使います。
/// 頂点の位置と法線に、シェイプの変化に強さを掛けたものを足します。強さは、普通は0から1の範囲で指定します。
/// 複数のシェイプの変化は、すべて足します。強さが0以下のシェイプでは変形しません。
///
/// 強さは、[`Dx::set_model_shape_rate`]で設定するほか、[`Dx::attach_model_anim`]で取り付けたアニメーションでも変わります。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::ShapeRateType;
///
/// let player = dx.load_model("player.mv1")?;
/// if let Some(smile) = dx.search_model_shape(&player, "笑い")? {
///     dx.set_model_shape_rate(&player, smile, 0.8, ShapeRateType::Add)?;
/// }
/// dx.draw_model(&player)?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - 番号の表すものがないときと、強さが無限大か非数のとき:
///   [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)。設定は変わりません。
impl Dx {
    /// シェイプで変形して描くかを設定します。`MV1SetUseShapeFlag`に当たります。
    ///
    /// 既定値は`true`です。`false`にすると、すべてのシェイプを使わずに描きます。シェイプの強さの設定は変わりません。
    #[doc(alias = "MV1SetUseShapeFlag")]
    pub fn set_model_use_shape_flag(&self, model: &Model, use_shape: bool) -> Result<(), Error> {
        model.0.get(self.enter())?.shapes.borrow_mut().is_used = use_shape;
        Ok(())
    }

    /// シェイプの数を返します。`MV1GetShapeNum`に当たります。
    #[doc(alias = "MV1GetShapeNum")]
    pub fn model_shape_num(&self, model: &Model) -> Result<usize, Error> {
        let base = &model.0.get(self.enter())?.base;
        Ok(base.data.borrow().shapes().len())
    }

    /// 名前が`name`のシェイプの番号を返します。`MV1SearchShape`に当たります。
    ///
    /// 複数あれば最初のものの番号を、なければ`None`を返します。
    #[doc(alias = "MV1SearchShape")]
    #[doc(alias = "MV1SearchShapeWithStrLen")]
    pub fn search_model_shape(&self, model: &Model, name: &str) -> Result<Option<usize>, Error> {
        let data = model.0.get(self.enter())?.base.data.borrow();
        Ok(data.shapes().iter().position(|shape| shape.name == name))
    }

    /// シェイプの名前を返します。`MV1GetShapeName`に当たります。
    #[doc(alias = "MV1GetShapeName")]
    pub fn model_shape_name(&self, model: &Model, shape_index: usize) -> Result<String, Error> {
        Ok(self.model_shape(model, shape_index)?.1.name.clone())
    }

    /// シェイプで変形するメッシュの数を返します。`MV1GetShapeTargetMeshNum`に当たります。
    #[doc(alias = "MV1GetShapeTargetMeshNum")]
    pub fn model_shape_target_mesh_num(
        &self,
        model: &Model,
        shape_index: usize,
    ) -> Result<usize, Error> {
        Ok(self.model_shape(model, shape_index)?.1.meshes.len())
    }

    /// シェイプで変形する`index`番目のメッシュの、モデルでの番号を返します。`MV1GetShapeTargetMesh`に当たります。
    #[doc(alias = "MV1GetShapeTargetMesh")]
    pub fn model_shape_target_mesh(
        &self,
        model: &Model,
        shape_index: usize,
        index: usize,
    ) -> Result<usize, Error> {
        let (_, shape) = self.model_shape(model, shape_index)?;
        check_index("index", index, shape.meshes.len())?;
        Ok(shape.meshes[index].mesh)
    }

    /// シェイプの強さを設定します。`MV1SetShapeRate`に当たります。
    ///
    /// `rate_type`は、アニメーションによる強さと合わせる方法です。既定値は、強さが0、方法が[`ShapeRateType::Add`]です。
    #[doc(alias = "MV1SetShapeRate")]
    pub fn set_model_shape_rate(
        &self,
        model: &Model,
        shape_index: usize,
        rate: f32,
        rate_type: ShapeRateType,
    ) -> Result<(), Error> {
        check_finite("rate", [rate])?;
        let (resource, _) = self.model_shape(model, shape_index)?;
        resource.shapes.borrow_mut().settings[shape_index] = ShapeRate { rate, rate_type };
        Ok(())
    }

    /// [`Dx::set_model_shape_rate`]で設定した強さを返します。`MV1GetShapeRate`に当たります。
    #[doc(alias = "MV1GetShapeRate")]
    pub fn model_shape_rate(&self, model: &Model, shape_index: usize) -> Result<f32, Error> {
        let (resource, _) = self.model_shape(model, shape_index)?;
        let rate = resource.shapes.borrow().settings[shape_index].rate;
        Ok(rate)
    }

    /// 設定とアニメーションを合わせた、シェイプの強さを返します。`MV1GetShapeApplyRate`に当たります。
    ///
    /// [`ShapeRateType::Add`]なら、設定した強さに、取り付けたすべてのアニメーションの強さに合成率を掛けたものを足します。
    /// [`ShapeRateType::Overwrite`]なら、設定した強さです。[`Dx::set_model_use_shape_flag`]の設定は反映しません。
    #[doc(alias = "MV1GetShapeApplyRate")]
    pub fn model_shape_apply_rate(&self, model: &Model, shape_index: usize) -> Result<f32, Error> {
        let (resource, _) = self.model_shape(model, shape_index)?;
        let data = resource.base.data.borrow();
        let setting = resource.shapes.borrow().settings[shape_index];
        let rate = (resource.animation.borrow())
            .with_anims(|anims| data.shape_apply_rate(shape_index, setting, anims));
        Ok(rate as f32)
    }
}
