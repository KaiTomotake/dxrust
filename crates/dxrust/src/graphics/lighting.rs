//! ライトとマテリアルの設定から、シェーダーに渡す値を求める処理。

use dxrust_core::{
    ColorF,
    math::{MatrixD, VectorD},
};

use super::{
    device::FeatureLevel,
    light::{LightParam, LightRangeAtten, LightState, LightType},
    material::MaterialSetting,
    transform::Transform,
};

/// 同時に計算するライトの数の上限。`lighting.hlsl`の`LIGHT_NUM`と同じ。
const LIGHT_NUM: usize = 6;

/// `lighting.hlsl`の`Lighting`と同じ並びの値。
pub(super) type LightingConstants = [[f32; 4]; 4 + 6 * LIGHT_NUM];

/// ライトの計算をする場所。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum LightingMode {
    Vertex,
    Pixel,
}

/// 3D描画の、面の色の決め方。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct Surface {
    /// 頂点の色の代わりに使う色。`None`なら、頂点の色を使う。
    pub(super) diffuse: Option<[f32; 4]>,
    /// 頂点の鏡面反射光の色の代わりに使う色。`None`なら、頂点の色を使う。
    pub(super) specular: Option<[f32; 3]>,
    /// `None`なら、ライトの計算をしない。このときの計算の値は、`Batch::set_lighting`で設定する。
    pub(super) lighting: Option<LightingMode>,
}

impl MaterialSetting {
    /// ライトの計算をする場所。計算をしないなら`None`。
    pub(super) fn lighting_mode(&self, level: FeatureLevel) -> Option<LightingMode> {
        self.use_lighting.then_some(
            if self.use_pixel_lighting && level >= FeatureLevel::Level10_0 {
                LightingMode::Pixel
            } else {
                LightingMode::Vertex
            },
        )
    }
}

/// 色ごとに掛ける。
fn multiply(a: ColorF, b: [f32; 3]) -> [f32; 3] {
    [a.r * b[0], a.g * b[1], a.b * b[2]]
}

fn rgb(ColorF { r, g, b, .. }: ColorF) -> [f32; 3] {
    [r, g, b]
}

fn with_w([x, y, z]: [f32; 3], w: f32) -> [f32; 4] {
    [x, y, z, w]
}

/// `Lighting`のうち、1つのライトの部分。
///
/// カメラから見た位置が`f32`で表せないほど遠ければ、光が届かないので`None`を返す。
fn light_constants(light: &LightParam, ambient: [f32; 3], view: &MatrixD) -> Option<[[f32; 4]; 6]> {
    let LightRangeAtten {
        range,
        atten0,
        atten1,
        atten2,
    } = light.range_atten;
    // 向きが決まらないビュー行列では、どこも照らさない。
    let direction = || light.direction.transform_sr(view).normalize();
    let zero = VectorD::new(0.0, 0.0, 0.0);
    let position = match light.light_type {
        LightType::Directional => -direction()?,
        LightType::Spot | LightType::Point => light.position.transform(view),
    };
    let [x, y, z] = [position.x, position.y, position.z].map(|value| value as f32);
    if ![x, y, z].iter().all(|value| value.is_finite()) {
        return None;
    }
    let (spot_direction, base, scale) = match light.light_type {
        LightType::Spot => {
            let (out_angle, in_angle) = light.angles;
            let [outer, inner] = [out_angle, in_angle].map(|angle| (f64::from(angle) / 2.0).cos());
            // 2つの角度の差が小さければ、縁がはっきりした光になる。
            (direction()?, outer, 1.0 / (inner - outer).max(1e-5))
        }
        // 余弦が0になり、どの位置でも弱めない。
        LightType::Directional | LightType::Point => (zero, -1.0, 1.0),
    };
    let (positional, range_pow2, attens) = match light.light_type {
        LightType::Directional => (0.0, f32::MAX, [1.0, 0.0, 0.0]),
        LightType::Spot | LightType::Point => {
            let range_pow2 = (f64::from(range) * f64::from(range)).min(f64::from(f32::MAX));
            (1.0, range_pow2 as f32, [atten0, atten1, atten2])
        }
    };
    let VectorD {
        x: spot_x,
        y: spot_y,
        z: spot_z,
    } = spot_direction;
    Some([
        [spot_x, spot_y, spot_z, base].map(|value| value as f32),
        [x, y, z, scale as f32],
        with_w(rgb(light.diffuse), positional),
        with_w(rgb(light.specular), range_pow2),
        with_w(multiply(light.ambient, ambient), 0.0),
        with_w(attens, 0.0),
    ])
}

impl LightState {
    /// シェーダーに渡す値。`bright`は、描画する色に掛ける輝度。
    pub(super) fn constants(&self, transform: &Transform, bright: [f32; 3]) -> LightingConstants {
        let setting = self.material.get();
        let material = setting.param;
        let ambient = multiply(material.ambient, bright);
        let emissive = multiply(material.emissive, bright);
        let global = multiply(setting.global_ambient, ambient);

        let lights: Vec<_> = self
            .enabled_params()
            .take(LIGHT_NUM)
            .filter_map(|light| light_constants(&light, ambient, &transform.camera.view))
            .collect();
        let mut constants = [[0.0; 4]; 4 + 6 * LIGHT_NUM];
        constants[0] = if transform.is_parallel_projection() {
            // 平行投影では、どの位置からも、視点は同じ向きにある。
            [0.0, 0.0, -1.0, 0.0]
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
        constants[1] = [
            global[0] + emissive[0],
            global[1] + emissive[1],
            global[2] + emissive[2],
            // 0の0乗を避ける。
            material.power.max(1e-6),
        ];
        constants[2] = match (setting.use_angle_attenuation, setting.use_half_lambert) {
            (true, false) => [1.0, 0.0, 0.0, 1.0],
            (true, true) => [0.5, 0.5, 1.0, 0.0],
            (false, _) => [0.0, 1.0, 0.0, 1.0],
        };
        constants[3][0] = lights.len() as f32;
        constants[4..][..lights.len() * 6].copy_from_slice(lights.as_flattened());
        constants
    }
}

/// 法線をビュー座標に変換するもの。
///
/// 拡大率が軸ごとに違っても面に垂直になるように、行列の余因子を使う。反転する行列でも、外側を向いたままになる。
pub(super) struct NormalTransform([VectorD; 3]);

impl NormalTransform {
    pub(super) fn new(world: &MatrixD, view: &MatrixD) -> Self {
        // 大きな値の積があふれないように、先に大きさをそろえる。
        let world = scaled_rows(rows(world));
        let [x, y, z] = scaled_rows(rows(view));
        let view = MatrixD::from_axes(x, y, z, VectorD::new(0.0, 0.0, 0.0));
        let [x, y, z] = world.map(|row| row.transform_sr(&view));
        let cofactors = [y.cross(z), z.cross(x), x.cross(y)];
        let sign = if x.dot(cofactors[0]) < 0.0 { -1.0 } else { 1.0 };
        Self(cofactors.map(|row| row * sign))
    }

    /// 長さを1にした、変換後の法線を返す。向きが決まらなければ、長さが0になる。
    pub(super) fn apply(&self, normal: VectorD) -> VectorD {
        let zero = VectorD::new(0.0, 0.0, 0.0);
        let Some(VectorD { x, y, z }) = normal.normalize() else {
            return zero;
        };
        let [row_x, row_y, row_z] = self.0;
        (row_x * x + row_y * y + row_z * z)
            .normalize()
            .unwrap_or(zero)
    }
}

/// 行列の、拡大と回転の成分の行。
fn rows(matrix: &MatrixD) -> [VectorD; 3] {
    [0, 1, 2].map(|i| VectorD::new(matrix.m[i][0], matrix.m[i][1], matrix.m[i][2]))
}

/// 絶対値が最大の成分を1にする。すべて0なら、そのまま返す。
fn scaled_rows(rows: [VectorD; 3]) -> [VectorD; 3] {
    let largest = rows
        .iter()
        .flat_map(|row| [row.x, row.y, row.z])
        .fold(0.0_f64, |largest, value| largest.max(value.abs()));
    if largest == 0.0 {
        return rows;
    }
    rows.map(|VectorD { x, y, z }| VectorD::new(x / largest, y / largest, z / largest))
}
