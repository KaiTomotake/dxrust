//! シェイプの強さと、頂点の変形。

use std::collections::HashMap;

use dxrust_core::math::VectorD;

use super::AnimPlayback;
use crate::ModelData;

/// 変形しないとみなす強さの上限。原典と同じ値。
const MIN_RATE: f64 = 0.000_000_1;

/// シェイプの強さの設定を、アニメーションの強さと合わせる方法です。DxLibの`DX_MV1_SHAPERATE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ShapeRateType {
    /// アニメーションの強さに足す。
    #[default]
    #[doc(alias = "DX_MV1_SHAPERATE_ADD")]
    Add,
    /// アニメーションの強さの代わりに使う。
    #[doc(alias = "DX_MV1_SHAPERATE_OVERWRITE")]
    Overwrite,
}

/// シェイプごとに設定する強さです。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShapeRate {
    /// 強さ。
    pub rate: f32,
    /// アニメーションの強さと合わせる方法。
    pub rate_type: ShapeRateType,
}

/// シェイプによる、メッシュの頂点の変化です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeOffset {
    /// 位置に足す値。
    pub position: VectorD,
    /// 法線に足す値。
    pub normal: VectorD,
}

impl ModelData {
    /// すべてのシェイプの、設定とアニメーションを合わせた強さを返します。
    ///
    /// `settings`は、シェイプごとの設定です。`anims`は、取り付けたアニメーションと、そのキーを持つモデルの組です。
    ///
    /// # Panics
    ///
    /// `settings`の数がシェイプの数より少ないとき。別のモデルに取り付けたものか、[`AnimPlayback::new`]に渡したものと
    /// 違うモデルを`anims`に渡して、番号の表すものがないとき。
    pub fn shape_apply_rates(
        &self,
        settings: &[ShapeRate],
        anims: &[(&AnimPlayback, &ModelData)],
    ) -> Vec<f64> {
        let mut rates: Vec<_> = settings
            .iter()
            .map(|setting| f64::from(setting.rate))
            .collect();
        for (index, frame) in self.frames.iter().enumerate() {
            if frame.shapes.is_empty() {
                continue;
            }
            for (playback, source) in anims.iter().filter(|(playback, _)| playback.use_shape) {
                for (shape, rate) in playback.shape_rates(source, index) {
                    let shape = frame.shapes.start + shape;
                    if settings[shape].rate_type == ShapeRateType::Add {
                        rates[shape] += rate;
                    }
                }
            }
        }
        rates
    }

    /// シェイプで変形するメッシュの番号と、その頂点([`Mesh::vertices`](crate::Mesh::vertices)と同じ順)の変化を返します。
    ///
    /// `rates`は、シェイプごとの強さです。強さが0以下のシェイプは使いません。
    /// 使うシェイプがないメッシュは含みません。
    pub fn shape_offsets(&self, rates: &[f64]) -> HashMap<usize, Vec<ShapeOffset>> {
        let mut offsets = HashMap::new();
        for (shape, &rate) in self.shapes.iter().zip(rates) {
            if rate < MIN_RATE || rate.is_nan() {
                continue;
            }
            for shape_mesh in &shape.meshes {
                let offsets = offsets.entry(shape_mesh.mesh).or_insert_with(|| {
                    let zero = VectorD::new(0.0, 0.0, 0.0);
                    let offset = ShapeOffset {
                        position: zero,
                        normal: zero,
                    };
                    vec![offset; self.meshes[shape_mesh.mesh].vertices.len()]
                });
                for vertex in &shape_mesh.vertices {
                    let offset = &mut offsets[vertex.vertex as usize];
                    offset.position += VectorD::from(vertex.position) * rate;
                    offset.normal += VectorD::from(vertex.normal) * rate;
                }
            }
        }
        offsets
    }
}
