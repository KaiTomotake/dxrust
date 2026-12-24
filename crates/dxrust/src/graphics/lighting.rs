//! ライトとマテリアルの設定から、シェーダーに渡す値を求める処理。

use dxrust_core::{
    ColorF,
    math::{MatrixD, VectorD},
};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;

use super::{
    device::FeatureLevel,
    light::{LightParam, LightRangeAtten, LightState, LightType},
    material::{MaterialParam, MaterialSetting},
    shadow_map::{SLOT_NUM, ShadowConstants},
    transform::Transform,
};

/// 同時に計算するライトの数の上限。`lighting.hlsl`の`LIGHT_NUM`と同じ。
const LIGHT_NUM: usize = 6;

/// `Light`の、4つの値の組の数。
const LIGHT_ROW_NUM: usize = 7;

/// `lighting.hlsl`の`Lighting`と同じ並びの値。
pub(super) type LightingConstants = [[f32; 4]; 4 + LIGHT_ROW_NUM * LIGHT_NUM];

/// 図形を描くときに使う、ライトの計算の値。
#[derive(Clone, PartialEq)]
pub(super) struct Lighting {
    pub(super) constants: LightingConstants,
    /// 影を付けないなら`None`。
    pub(super) shadow: Option<Shadow>,
}

/// 影の計算に使う値と、シャドウマップ。
#[derive(Clone, PartialEq)]
pub(super) struct Shadow {
    pub(super) constants: ShadowConstants,
    pub(super) maps: [Option<ID3D11ShaderResourceView>; SLOT_NUM],
}

/// ライトの計算をする場所。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum LightingMode {
    Vertex,
    Pixel,
    /// 画素ごとに、影も付ける。
    PixelShadow,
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
    ///
    /// 影は画素ごとに変わるので、`shadow`(影を付けるか)が真なら、設定によらず画素ごとに計算する。シャドウマップは、
    /// 機能レベル10.0以上でだけ作れる。
    pub(super) fn lighting_mode(&self, level: FeatureLevel, shadow: bool) -> Option<LightingMode> {
        self.use_lighting.then_some(if shadow {
            LightingMode::PixelShadow
        } else if self.use_pixel_lighting && level >= FeatureLevel::Level10_0 {
            LightingMode::Pixel
        } else {
            LightingMode::Vertex
        })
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
fn light_constants(
    light: &LightParam,
    ambient: [f32; 3],
    view: &MatrixD,
) -> Option<[[f32; 4]; LIGHT_ROW_NUM]> {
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
        with_w(
            light.use_shadow_maps.map(|used| f32::from(u8::from(!used))),
            0.0,
        ),
    ])
}

impl LightState {
    /// 計算に使うライトの設定と、`lighting.hlsl`に渡す値。`ambient`は、環境光に掛ける値。
    fn light_rows(
        &self,
        transform: &Transform,
        ambient: [f32; 3],
    ) -> impl Iterator<Item = (LightParam, [[f32; 4]; LIGHT_ROW_NUM])> {
        let view = transform.camera.view;
        self.enabled_params()
            .take(LIGHT_NUM)
            .filter_map(move |light| Some((light, light_constants(&light, ambient, &view)?)))
    }

    /// 計算に使うライトの設定と、材質の色を掛けずに求めた値。
    pub(super) fn light_constants(
        &self,
        transform: &Transform,
    ) -> Vec<(LightParam, [[f32; 4]; LIGHT_ROW_NUM])> {
        self.light_rows(transform, [1.0; 3]).collect()
    }

    /// シェーダーに渡す値。`bright`は、描画する色に掛ける輝度。
    pub(super) fn constants(&self, transform: &Transform, bright: [f32; 3]) -> LightingConstants {
        self.constants_with_material(transform, bright, &self.material.get().param)
    }

    /// 材質を指定して、ライトの計算の値を求める。
    pub(super) fn constants_with_material(
        &self,
        transform: &Transform,
        bright: [f32; 3],
        material: &MaterialParam,
    ) -> LightingConstants {
        let setting = self.material.get();
        let ambient = multiply(material.ambient, bright);
        let emissive = multiply(material.emissive, bright);
        let global = multiply(setting.global_ambient, ambient);

        let lights: Vec<_> = self
            .light_rows(transform, ambient)
            .map(|(_, rows)| rows)
            .collect();
        let mut constants = [[0.0; 4]; 4 + LIGHT_ROW_NUM * LIGHT_NUM];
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
        constants[4..][..lights.len() * LIGHT_ROW_NUM].copy_from_slice(lights.as_flattened());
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

    /// シェーダーに渡す行。法線のX、Y、Zに順に掛けて足すと、変換後の向きになる。長さは1にならない。
    pub(super) fn to_f32(&self) -> [[f32; 4]; 3] {
        scaled_rows(self.0)
            .map(|VectorD { x, y, z }| with_w([x, y, z].map(|value| value as f32), 0.0))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> VectorD {
        VectorD::new(x, y, z)
    }

    #[track_caller]
    fn assert_near(actual: VectorD, expected: VectorD) {
        assert!(
            (actual - expected).size() < 1e-12,
            "{actual:?} {expected:?}"
        );
    }

    const IDENTITY: MatrixD = MatrixD::scaling(VectorD::new(1.0, 1.0, 1.0));

    #[test]
    fn 画素ごとの計算は機能レベル10_0以上だけで使う() {
        use FeatureLevel as Level;
        use LightingMode::{Pixel, Vertex};

        let setting = MaterialSetting::default();
        for (level, expected) in [
            (Level::Level9_1, Vertex),
            (Level::Level9_2, Vertex),
            (Level::Level9_3, Vertex),
            (Level::Level10_0, Pixel),
            (Level::Level10_1, Pixel),
            (Level::Level11_0, Pixel),
            (Level::Level11_1, Pixel),
        ] {
            assert_eq!(
                setting.lighting_mode(level, false),
                Some(expected),
                "{level:?}"
            );
            let vertex = MaterialSetting {
                use_pixel_lighting: false,
                ..setting
            };
            assert_eq!(
                vertex.lighting_mode(level, false),
                Some(Vertex),
                "{level:?}"
            );
            let unlit = MaterialSetting {
                use_lighting: false,
                ..setting
            };
            for shadow in [false, true] {
                assert_eq!(unlit.lighting_mode(level, shadow), None, "{level:?}");
            }
        }
        // 影を付けるときは、頂点ごとに計算する設定でも、画素ごとに計算する。
        for use_pixel_lighting in [true, false] {
            let setting = MaterialSetting {
                use_pixel_lighting,
                ..setting
            };
            assert_eq!(
                setting.lighting_mode(Level::Level10_0, true),
                Some(LightingMode::PixelShadow)
            );
        }
    }

    #[test]
    fn 法線は変換後の面に垂直で外側を向く() {
        let rotation = MatrixD::rotation_x(0.7) * MatrixD::rotation_y(-1.9);
        let (u, w) = (v(1.0, 2.0, -0.5), v(-0.3, 0.4, 2.0));
        let normal = u.cross(w);
        for scale in [
            v(1.0, 1.0, 1.0),
            v(3.0, 0.2, 5.0),
            // 反転する行列。
            v(-1.0, 1.0, 1.0),
            v(-2.0, -3.0, -0.5),
        ] {
            let world = MatrixD::scaling(scale) * rotation;
            let view = MatrixD::rotation_z(0.4) * MatrixD::translation(v(10.0, 20.0, 30.0));
            let actual = NormalTransform::new(&world, &view).apply(normal);
            let to_view = |value: VectorD| value.transform_sr(&world).transform_sr(&view);
            assert!((actual.size() - 1.0).abs() < 1e-12, "{scale:?}");
            assert!(actual.dot(to_view(u)).abs() < 1e-12, "{scale:?}");
            assert!(actual.dot(to_view(w)).abs() < 1e-12, "{scale:?}");
            // 元の法線の側にある点は、変換後も法線の側にある。
            assert!(actual.dot(to_view(normal)) > 0.0, "{scale:?}");
        }
    }

    #[test]
    fn 極端な行列でも法線の向きが決まる() {
        let normal = v(0.0, 3.0, 4.0);
        for scale in [1e-150, 1e-20, 1e20, 1e200] {
            let world = MatrixD::scaling(v(scale, scale, scale));
            let actual = NormalTransform::new(&world, &IDENTITY).apply(normal);
            assert_near(actual, v(0.0, 0.6, 0.8));
            let actual = NormalTransform::new(&IDENTITY, &world).apply(normal * scale);
            assert_near(actual, v(0.0, 0.6, 0.8));
        }
        // 厚さが0になる行列では、つぶれた面に垂直になる。
        let flat = MatrixD::scaling(v(1.0, 1.0, 0.0));
        let actual = NormalTransform::new(&flat, &IDENTITY).apply(normal);
        assert_near(actual, v(0.0, 0.0, 1.0));
        // 向きが決まらなければ、長さが0になる。
        let zero = v(0.0, 0.0, 0.0);
        let point = MatrixD::scaling(zero);
        assert_eq!(NormalTransform::new(&point, &IDENTITY).apply(normal), zero);
        assert_eq!(NormalTransform::new(&IDENTITY, &IDENTITY).apply(zero), zero);
    }

    /// シェーダーは、渡された行を使って、`apply`と同じ向きを求める。
    #[test]
    fn シェーダーに渡す法線の行は極端な行列でも桁があふれない() {
        let normal = v(0.0, 0.6, 0.8);
        for scale in [
            v(1.0, 1.0, 1.0),
            v(3.0, 0.2, -5.0),
            v(1.0, 1e-30, 1e-30),
            v(1e200, 1e200, 1e200),
        ] {
            let world = MatrixD::scaling(scale) * MatrixD::rotation_x(0.4);
            let transform = NormalTransform::new(&world, &MatrixD::rotation_y(0.7));
            let rows = transform.to_f32();
            let largest = (rows.as_flattened().iter()).fold(0.0_f32, |a, b| a.max(b.abs()));
            assert_eq!(largest, 1.0, "{scale:?}");
            let sum =
                |i: usize| f64::from(rows[1][i]) * normal.y + f64::from(rows[2][i]) * normal.z;
            let actual = v(sum(0), sum(1), sum(2)).normalize().unwrap();
            let difference = (actual - transform.apply(normal)).size();
            assert!(difference < 1e-6, "{scale:?} {difference}");
        }
    }

    #[test]
    fn ライトの位置と向きをビュー座標に変換する() {
        let view = MatrixD::translation(v(-1e9, 0.0, 5.0));
        let mut light = LightParam::default();
        light.light_type = LightType::Point;
        light.position = v(1e9 + 0.25, 2.0, 3.0);
        light.range_atten = LightRangeAtten {
            range: 1e30,
            atten0: 1.0,
            atten1: 2.0,
            atten2: 3.0,
        };
        let constants = light_constants(&light, [0.5, 1.0, 2.0], &view).unwrap();
        // 引き算を`f64`でするので、原点から遠くても誤差が出ない。
        assert_eq!(constants[1][..3], [0.25, 2.0, 8.0]);
        // 2乗が`f32`の範囲を超える距離は、有限の最大の値になる。
        assert_eq!(constants[3][3], f32::MAX);
        assert_eq!(constants[4][..3], [0.33 * 0.5, 0.33, 0.33 * 2.0]);
        assert_eq!(constants[5][..3], [1.0, 2.0, 3.0]);

        let mut far = light;
        far.position = v(0.0, -1e300, 0.0);
        assert!(light_constants(&far, [1.0; 3], &view).is_none());
        // 向きが決まらない行列では、向きを使うライトだけが照らさない。
        let point = MatrixD::scaling(v(0.0, 0.0, 0.0));
        for (light_type, is_lit) in [
            (LightType::Directional, false),
            (LightType::Spot, false),
            (LightType::Point, true),
        ] {
            light.light_type = light_type;
            let constants = light_constants(&light, [1.0; 3], &point);
            assert_eq!(constants.is_some(), is_lit, "{light_type:?}");
        }
    }
}
