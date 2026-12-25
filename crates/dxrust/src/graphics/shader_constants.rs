//! 利用者のシェーダーに渡す、ライブラリの定数バッファ。
//!
//! 並びは、原典の`DxShader_Common_D3D11.h`、`DxShader_VS_D3D11.h`、`DxShader_PS_D3D11.h`と同じ。
//! 整数の値は、同じビット列の`f32`として入れる。

use std::cell::OnceCell;

use dxrust_core::math::MatrixD;
use dxrust_model::AlphaTest;
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_CONSTANT_BUFFER, ID3D11Buffer};

use super::{
    MaterialParam,
    batch::{BONE_NUM, BoneRows, ConstantBuffers, create_buffer, to_clip},
    depth_fog::{FogMode, ShaderFog, TextureTransform},
    device::Device,
    light::{LightState, LightType},
    lighting::Shadow,
    state::DrawSetting,
    transform::Transform,
};
use crate::GraphicsError;

type Row = [f32; 4];

/// `DX_CMP_GREATER`。
const CMP_GREATER: u32 = 5;
/// ライトの数。
const LIGHT_NUM: usize = 6;
/// シャドウマップの数。
const SHADOW_MAP_NUM: usize = 3;
/// 原典の`E`と同じ値。
const E: f32 = std::f32::consts::E;

/// 定数バッファの種類。
#[derive(Clone, Copy)]
enum Slot {
    /// 頂点とピクセルシェーダーのb0。`DX_D3D11_CONST_BUFFER_COMMON`。
    Common,
    /// 頂点シェーダーのb1。`DX_D3D11_VS_CONST_BUFFER_BASE`。
    VertexBase,
    /// 頂点シェーダーのb2。`DX_D3D11_VS_CONST_BUFFER_OTHERMATRIX`。
    OtherMatrix,
    /// 頂点シェーダーのb3。`DX_D3D11_VS_CONST_BUFFER_LOCALWORLDMATRIX`。
    LocalWorldMatrix,
    /// ピクセルシェーダーのb1。`DX_D3D11_PS_CONST_BUFFER_BASE`。
    PixelBase,
    /// ピクセルシェーダーのb2。`DX_D3D11_PS_CONST_BUFFER_SHADOWMAP`。
    ShadowMap,
}

impl Slot {
    const ALL: [Self; 6] = [
        Self::Common,
        Self::VertexBase,
        Self::OtherMatrix,
        Self::LocalWorldMatrix,
        Self::PixelBase,
        Self::ShadowMap,
    ];

    /// 値の行の数。
    const fn row_num(self) -> usize {
        match self {
            Self::Common => 7 * LIGHT_NUM + 4 + 2 * 4,
            Self::VertexBase => 4 + 4 + 3 + 3 + 1 + 1,
            Self::OtherMatrix => SHADOW_MAP_NUM * (4 + 2),
            Self::LocalWorldMatrix => BONE_NUM * 3,
            Self::PixelBase => 5,
            Self::ShadowMap => SHADOW_MAP_NUM * 2,
        }
    }
}

/// 利用者のシェーダーに渡す値。
pub(super) struct ShaderConstants([Vec<Row>; Slot::ALL.len()]);

/// `ShaderConstants`を入れるバッファ。最初に使うときに作る。
#[derive(Default)]
pub(super) struct ShaderConstantBuffers(OnceCell<[ID3D11Buffer; Slot::ALL.len()]>);

/// `ShaderConstants`を求めるもの。
pub(super) struct ShaderInput<'a> {
    pub(super) setting: &'a DrawSetting,
    pub(super) lights: &'a LightState,
    pub(super) transform: &'a Transform,
    /// ビュー座標を、描画先の画素の座標にする行列。
    pub(super) projection: &'a MatrixD,
    pub(super) shadow: Option<&'a Shadow>,
    pub(super) target_size: (u32, u32),
    pub(super) reversed_z: bool,
    /// 色の倍率を掛けた材質。
    pub(super) material: MaterialParam,
    pub(super) use_vertex_diffuse: bool,
    pub(super) use_vertex_specular: bool,
    /// 鏡面反射光の色が0でないか。
    pub(super) uses_specular: bool,
    /// 不透明度に掛ける値。
    pub(super) factor_alpha: f32,
    pub(super) mul_alpha: bool,
    pub(super) alpha_test: Option<AlphaTest>,
    /// 材質の種類ごとの値。
    pub(super) type_params: [f32; 3],
    /// 描く色に足す値。255で、最大の明るさを足す。
    pub(super) add_color: [i32; 3],
    pub(super) outline_width: f32,
    pub(super) texture_transform: TextureTransform,
    /// 頂点を、ビュー座標にする行列。
    pub(super) local_view: BoneRows,
    /// ボーンごとの、頂点をビュー座標にする行列。
    pub(super) bones: Option<&'a [BoneRows]>,
}

fn int(value: u32) -> f32 {
    f32::from_bits(value)
}

fn flag(value: bool) -> f32 {
    f32::from(u8::from(value))
}

/// 行ベクトルに掛ける行列の、最初の3列。原典のシェーダーは、列ごとに内積を求める。
fn columns(rows: &BoneRows) -> [Row; 3] {
    [0, 1, 2].map(|column| rows.map(|row| row[column]))
}

fn transpose(rows: &[Row; 4]) -> [Row; 4] {
    [0, 1, 2, 3].map(|column| rows.map(|row| row[column]))
}

const IDENTITY: [Row; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

impl ShaderConstants {
    pub(super) fn new(input: &ShaderInput<'_>) -> Self {
        Self(Slot::ALL.map(|slot| {
            let mut rows = match slot {
                Slot::Common => input.common(),
                Slot::VertexBase => input.vertex_base(),
                Slot::OtherMatrix => input.other_matrix(),
                Slot::LocalWorldMatrix => (input.bones.unwrap_or_default().iter())
                    .flat_map(columns)
                    .collect(),
                Slot::PixelBase => input.pixel_base(),
                Slot::ShadowMap => input.shadow_map(),
            };
            // バッファと同じ大きさにそろえる。
            rows.resize(slot.row_num(), [0.0; 4]);
            rows
        }))
    }
}

impl ShaderInput<'_> {
    fn common(&self) -> Vec<Row> {
        let MaterialParam {
            diffuse,
            ambient,
            specular,
            emissive,
            power,
        } = self.material;
        let ambient = [ambient.r, ambient.g, ambient.b, ambient.a];
        let mut rows = Vec::new();
        for (param, light) in (self.lights).light_constants(self.transform) {
            let [
                [spot_x, spot_y, spot_z, outer],
                [x, y, z, scale],
                [diffuse_r, diffuse_g, diffuse_b, _],
                [specular_r, specular_g, specular_b, range_pow2],
                _,
                [atten0, atten1, atten2, _],
                _,
            ] = light;
            let (light_type, position, direction) = match param.light_type {
                LightType::Point => (1, [x, y, z], [0.0; 3]),
                LightType::Spot => (2, [x, y, z], [spot_x, spot_y, spot_z]),
                LightType::Directional => (3, [0.0; 3], [-x, -y, -z]),
            };
            let is_spot = param.light_type == LightType::Spot;
            let light_ambient = param.ambient;
            let light_ambient = [
                light_ambient.r,
                light_ambient.g,
                light_ambient.b,
                light_ambient.a,
            ];
            rows.extend([
                [int(light_type), 0.0, 0.0, 0.0],
                [position[0], position[1], position[2], range_pow2],
                // 最後は、スポットライトの内側と外側の間の、弱まり方の指数。
                [direction[0], direction[1], direction[2], 1.0],
                [
                    diffuse_r,
                    diffuse_g,
                    diffuse_b,
                    if is_spot { outer } else { 0.0 },
                ],
                [
                    specular_r,
                    specular_g,
                    specular_b,
                    if is_spot { scale } else { 0.0 },
                ],
                std::array::from_fn(|i| light_ambient[i] * ambient[i]),
                [atten0, atten1, atten2, 0.0],
            ]);
        }
        rows.resize(7 * LIGHT_NUM, [0.0; 4]);

        let global = self.lights.material.get().global_ambient;
        let global = [global.r, global.g, global.b, global.a];
        let emissive = [emissive.r, emissive.g, emissive.b, emissive.a];
        let [param0, param1, param2] = self.type_params;
        rows.extend([
            [diffuse.r, diffuse.g, diffuse.b, diffuse.a],
            [specular.r, specular.g, specular.b, specular.a],
            std::array::from_fn(|i| global[i] * ambient[i] + emissive[i]),
            // 0の0乗を避ける。
            [power.max(1e-11), param0, param1, param2],
        ]);
        for fog in self.setting.depth_fog.shader_fogs() {
            let ShaderFog {
                mode,
                color: [red, green, blue],
                linear_add,
                linear_div,
                density,
                density_start,
            } = fog;
            let mode = match mode {
                None => 0,
                Some(FogMode::Exp) => 1,
                Some(FogMode::Exp2) => 2,
                Some(FogMode::Linear) => 3,
            };
            rows.extend([
                [int(mode), 0.0, 0.0, 0.0],
                [linear_add, linear_div, density, density_start],
                [E, 0.0, 0.0, 0.0],
                [red, green, blue, 1.0],
            ]);
        }
        rows
    }

    fn vertex_base(&self) -> Vec<Row> {
        let to_clip =
            |matrix: &MatrixD| transpose(&to_clip(&matrix.m, self.target_size, self.reversed_z));
        let mut rows = Vec::new();
        rows.extend(to_clip(&MatrixD::IDENTITY));
        rows.extend(to_clip(self.projection));
        // `LocalWorldMatrix`でビュー座標まで変換するので、ビュー行列は何もしない。
        rows.extend(&IDENTITY[..3]);
        rows.extend(columns(&self.local_view));
        rows.push([self.outline_width; 4]);
        rows.push([
            flag(self.use_vertex_diffuse),
            flag(self.use_vertex_specular),
            flag(self.uses_specular),
            0.0,
        ]);
        rows
    }

    fn other_matrix(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for index in 0..SHADOW_MAP_NUM {
            // 使わない番号は、どこも範囲の外にする。
            let [x, y, z] = match self.map_constants(index) {
                Some(&[x, y, z, _]) => [x, y, z],
                None => [[0.0, 0.0, 0.0, 2.0]; 3],
            };
            rows.extend([x, y, z, IDENTITY[3]]);
        }
        // 頂点の座標の3番目と4番目はどちらも1なので、平行移動の量は、3番目にまとめて渡す。
        rows.extend((self.texture_transform).map(|[u, v, offset]| [u, v, offset, 0.0]));
        rows.extend([IDENTITY[0], IDENTITY[1]].repeat(SHADOW_MAP_NUM - 1));
        rows
    }

    fn pixel_base(&self) -> Vec<Row> {
        // 材質の設定がなければ、必ず描く。
        let (function, reference) = match self.alpha_test {
            Some(AlphaTest {
                function,
                reference,
            }) => (function.code(), reference),
            None => (CMP_GREATER, -1),
        };
        let light = self.lights.material.get();
        let [red, green, blue] = (self.add_color).map(|value| (f64::from(value) / 255.0) as f32);
        vec![
            [1.0, 1.0, 1.0, self.factor_alpha],
            [
                flag(self.mul_alpha),
                (f64::from(reference) / 255.0) as f32,
                0.0,
                0.0,
            ],
            [
                int(function),
                int(u32::from(!light.use_angle_attenuation)),
                int(u32::from(light.use_half_lambert)),
                0.0,
            ],
            [0.0; 4],
            [red, green, blue, 0.0],
        ]
    }

    fn shadow_map(&self) -> Vec<Row> {
        let lights = (self.lights).light_constants(self.transform);
        (0..SHADOW_MAP_NUM)
            .flat_map(|index| {
                let Some(&[.., [adjust_depth, sharpness, ..]]) = self.map_constants(index) else {
                    return [[1.0, 0.0, 1.0, 1.0], [1.0, 0.0, 0.0, 0.0]];
                };
                // 影を付けないライトなら1。
                let [light0, light1, light2] = [0, 1, 2]
                    .map(|light| (lights.get(light)).map_or(1.0, |(_, light)| light[6][index]));
                [
                    [adjust_depth, sharpness.recip(), light0, light1],
                    [light2, 0.0, 0.0, 0.0],
                ]
            })
            .collect()
    }

    /// `index`番目のシャドウマップの値。使わないなら`None`。
    fn map_constants(&self, index: usize) -> Option<&[Row; 4]> {
        let shadow = self.shadow?;
        shadow.maps[index].as_ref()?;
        Some(&shadow.constants[index])
    }
}

impl ShaderConstantBuffers {
    /// `constants`をバッファに書き込み、頂点、ジオメトリ、ピクセルシェーダーに渡すバッファを返す。
    pub(super) fn update(
        &self,
        device: &Device,
        constants: &ShaderConstants,
    ) -> Result<[ConstantBuffers; 3], GraphicsError> {
        let buffers = match self.0.get() {
            Some(buffers) => buffers,
            None => {
                let create = |slot: Slot| {
                    let bytes = slot.row_num() * size_of::<Row>();
                    create_buffer(device, bytes, D3D11_BIND_CONSTANT_BUFFER, false)
                };
                let [common, base, other, local, pixel, shadow] = Slot::ALL;
                let created = [
                    create(common)?,
                    create(base)?,
                    create(other)?,
                    create(local)?,
                    create(pixel)?,
                    create(shadow)?,
                ];
                self.0.get_or_init(|| created)
            }
        };
        for (buffer, rows) in buffers.iter().zip(&constants.0) {
            // SAFETY: バッファは、`rows`と同じ大きさで、同じデバイスで`USAGE_DEFAULT`として作った。
            // `rows`は、呼び出しの間有効である。
            unsafe {
                let data = rows.as_ptr().cast();
                (device.context).UpdateSubresource(buffer, 0, None, data, 0, 0);
            }
        }
        let [
            common,
            vertex_base,
            other_matrix,
            local_world,
            pixel_base,
            shadow_map,
        ] = buffers;
        let stage = |slots: &[&ID3D11Buffer]| -> ConstantBuffers {
            std::array::from_fn(|slot| slots.get(slot).map(|&buffer| buffer.clone()))
        };
        Ok([
            stage(&[common, vertex_base, other_matrix, local_world]),
            stage(&[]),
            stage(&[common, pixel_base, shadow_map]),
        ])
    }
}
