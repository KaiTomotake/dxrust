//! 同じ状態で描く図形(三角形、線分、点)をまとめて、GPUに渡す処理。

mod geometry;
mod user_shader;

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    hash::Hash,
};

use dxrust_core::{ColorU8, math::VectorD};
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, RECT},
        Graphics::{
            Direct3D::{
                D3D_PRIMITIVE_TOPOLOGY,
                D3D11_PRIMITIVE_TOPOLOGY_LINELIST,
                D3D11_PRIMITIVE_TOPOLOGY_POINTLIST,
                D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            },
            Direct3D11::{
                D3D11_BIND_CONSTANT_BUFFER,
                D3D11_BIND_FLAG,
                D3D11_BIND_SHADER_RESOURCE,
                D3D11_BIND_VERTEX_BUFFER,
                D3D11_BLEND_DESC,
                D3D11_BUFFER_DESC,
                D3D11_COMPARISON_ALWAYS,
                D3D11_COMPARISON_EQUAL,
                D3D11_COMPARISON_FUNC,
                D3D11_COMPARISON_GREATER,
                D3D11_COMPARISON_GREATER_EQUAL,
                D3D11_COMPARISON_LESS,
                D3D11_COMPARISON_LESS_EQUAL,
                D3D11_COMPARISON_NEVER,
                D3D11_COMPARISON_NOT_EQUAL,
                D3D11_CPU_ACCESS_WRITE,
                D3D11_CULL_BACK,
                D3D11_CULL_FRONT,
                D3D11_CULL_NONE,
                D3D11_DEPTH_STENCIL_DESC,
                D3D11_DEPTH_WRITE_MASK_ALL,
                D3D11_DEPTH_WRITE_MASK_ZERO,
                D3D11_FILL_SOLID,
                D3D11_FILL_WIREFRAME,
                D3D11_FILTER_ANISOTROPIC,
                D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                D3D11_FILTER_MIN_MAG_MIP_POINT,
                D3D11_FLOAT32_MAX,
                D3D11_INPUT_ELEMENT_DESC,
                D3D11_INPUT_PER_VERTEX_DATA,
                D3D11_MAP_WRITE_DISCARD,
                D3D11_MAP_WRITE_NO_OVERWRITE,
                D3D11_MAPPED_SUBRESOURCE,
                D3D11_MIP_LOD_BIAS_MIN,
                D3D11_RASTERIZER_DESC,
                D3D11_SAMPLER_DESC,
                D3D11_SUBRESOURCE_DATA,
                D3D11_TEXTURE_ADDRESS_BORDER,
                D3D11_TEXTURE_ADDRESS_CLAMP,
                D3D11_TEXTURE_ADDRESS_MIRROR,
                D3D11_TEXTURE_ADDRESS_WRAP,
                D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_DEFAULT,
                D3D11_USAGE_DYNAMIC,
                D3D11_USAGE_IMMUTABLE,
                D3D11_VIEWPORT,
                ID3D11BlendState,
                ID3D11Buffer,
                ID3D11DepthStencilState,
                ID3D11InputLayout,
                ID3D11PixelShader,
                ID3D11RasterizerState,
                ID3D11RenderTargetView,
                ID3D11SamplerState,
                ID3D11ShaderResourceView,
                ID3D11VertexShader,
            },
            Dxgi::Common::{
                DXGI_FORMAT,
                DXGI_FORMAT_R8G8B8A8_UINT,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                DXGI_FORMAT_R32G32_FLOAT,
                DXGI_FORMAT_R32G32B32_FLOAT,
                DXGI_FORMAT_R32G32B32A32_FLOAT,
                DXGI_SAMPLE_DESC,
            },
        },
    },
    core::s,
};

pub(crate) use self::geometry::Geometry;
pub(super) use self::{
    geometry::{BufferConstants, BufferDraw},
    user_shader::{ConstantBuffers, ShaderOutput, ShaderSet},
};
use super::{
    blend::CustomBlend,
    depth_fog::{Culling, DepthKey, FogMode, RasterizerKey, State3d, TextureAddressMode},
    device::{Device, FeatureLevel},
    lighting::{Lighting, LightingConstants, LightingMode},
    screen::{Screen, ZBuffer},
    shader::{self, EffectShader, Stage},
    shadow_map::ShadowConstants,
    state::{BlendKey, CmpType, DrawMode, DrawState, SamplerKey},
};
use crate::{
    GraphicsError,
    Rect,
    error::{OsError, OsResultExt as _, required},
};

/// 2D描画のシェーダー。
pub(super) const SHADER: &str = include_str!("../../shaders/base.hlsl");
/// ブレンド画像を合成する、2D描画のシェーダー。
pub(super) const SHADER_BLEND_GRAPH: &str = concat!(
    "#define BLEND_GRAPH\n",
    include_str!("../../shaders/base.hlsl")
);
/// 3D描画のシェーダー。
pub(super) const SHADER_3D: &str =
    concat!("#define DRAW_3D\n", include_str!("../../shaders/base.hlsl"));

/// シャドウマップに3D描画をするシェーダー。
pub(super) const SHADER_SHADOW_MAP: &str = concat!(
    "#define DRAW_3D\n#define SHADOW_MAP\n",
    include_str!("../../shaders/base.hlsl")
);

/// 最初に使うときに作る、3D描画のシェーダー。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum LazyShader {
    Lighting(LightingMode),
    ShadowMap,
    /// 頂点バッファから描くときだけに使う。
    Effect(MeshEffect),
}

/// モデルのメッシュの、特別な描き方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum MeshEffect {
    /// 法線の向きに広げて、輪郭線にする。
    Outline,
    /// ビュー座標での法線を1つ目、位置を2つ目の描画先に書き込む。機能レベル10.0以上でだけ使う。
    NormalDepth,
}

impl LazyShader {
    pub(super) fn source(self) -> &'static str {
        match self {
            Self::Lighting(mode) => mode.shader(),
            Self::ShadowMap => SHADER_SHADOW_MAP,
            Self::Effect(MeshEffect::Outline) => concat!(
                "#define DRAW_3D\n#define OUTLINE\n",
                include_str!("../../shaders/base.hlsl")
            ),
            Self::Effect(MeshEffect::NormalDepth) => concat!(
                "#define DRAW_3D\n#define LIGHTING\n#define NORMAL_DEPTH\n",
                include_str!("../../shaders/lighting.hlsl"),
                include_str!("../../shaders/base.hlsl")
            ),
        }
    }
}

impl LightingMode {
    /// ライトを計算する3D描画のシェーダー。
    pub(super) fn shader(self) -> &'static str {
        match self {
            Self::Vertex => concat!(
                "#define DRAW_3D\n#define LIGHTING\n#define VERTEX_LIGHTING\n",
                include_str!("../../shaders/lighting.hlsl"),
                include_str!("../../shaders/base.hlsl")
            ),
            Self::Pixel => concat!(
                "#define DRAW_3D\n#define LIGHTING\n#define PIXEL_LIGHTING\n",
                include_str!("../../shaders/lighting.hlsl"),
                include_str!("../../shaders/base.hlsl")
            ),
            Self::PixelShadow => concat!(
                "#define DRAW_3D\n#define LIGHTING\n#define PIXEL_LIGHTING\n",
                include_str!("../../shaders/shadow.hlsl"),
                include_str!("../../shaders/lighting.hlsl"),
                include_str!("../../shaders/base.hlsl")
            ),
        }
    }
}

/// 頂点バッファから描く、3D描画のシェーダー。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct BufferShader {
    /// `None`なら、ライトを計算しない。
    pub(super) shader: Option<LazyShader>,
    /// ボーンの行列で変形するか。機能レベル10.0以上でだけ使う。
    pub(super) skinning: bool,
    /// `MaterialMaps`の画像を使うか。機能レベル10.0以上でだけ使う。
    pub(super) maps: bool,
}

impl BufferShader {
    pub(super) fn source(self) -> String {
        let source = match self.shader {
            shader if self.maps => MapShader::from(shader).source(),
            shader => shader.map_or(SHADER_3D, LazyShader::source),
        };
        let skinning = if self.skinning {
            "#define SKINNING\n"
        } else {
            ""
        };
        format!("#define VERTEX_BUFFER\n{skinning}{source}")
    }
}

/// `MaterialMaps`の画像を使うシェーダーの種類。
#[derive(Debug, Clone, Copy)]
enum MapShader {
    Unlit,
    Lit,
    LitShadow,
    ShadowMap,
    NormalDepth,
}

impl From<Option<LazyShader>> for MapShader {
    fn from(shader: Option<LazyShader>) -> Self {
        match shader {
            // 輪郭線では、`MaterialMaps`の画像を使わない。
            None | Some(LazyShader::Effect(MeshEffect::Outline)) => Self::Unlit,
            // 画像による明るさの違いが出るように、必ず画素ごとに計算する。
            Some(LazyShader::Lighting(LightingMode::Vertex | LightingMode::Pixel)) => Self::Lit,
            Some(LazyShader::Lighting(LightingMode::PixelShadow)) => Self::LitShadow,
            Some(LazyShader::ShadowMap) => Self::ShadowMap,
            Some(LazyShader::Effect(MeshEffect::NormalDepth)) => Self::NormalDepth,
        }
    }
}

impl MapShader {
    fn source(self) -> &'static str {
        match self {
            Self::Unlit => concat!(
                "#define DRAW_3D\n#define MATERIAL_MAPS\n",
                include_str!("../../shaders/model_material.hlsl"),
                include_str!("../../shaders/base.hlsl")
            ),
            Self::Lit => concat!(
                "#define DRAW_3D\n#define MATERIAL_MAPS\n#define LIGHTING\n#define PIXEL_LIGHTING\n",
                include_str!("../../shaders/lighting.hlsl"),
                include_str!("../../shaders/model_material.hlsl"),
                include_str!("../../shaders/base.hlsl")
            ),
            Self::LitShadow => concat!(
                "#define DRAW_3D\n#define MATERIAL_MAPS\n#define LIGHTING\n#define PIXEL_LIGHTING\n",
                include_str!("../../shaders/shadow.hlsl"),
                include_str!("../../shaders/lighting.hlsl"),
                include_str!("../../shaders/model_material.hlsl"),
                include_str!("../../shaders/base.hlsl")
            ),
            Self::ShadowMap => concat!(
                "#define DRAW_3D\n#define MATERIAL_MAPS\n#define SHADOW_MAP\n",
                include_str!("../../shaders/model_material.hlsl"),
                include_str!("../../shaders/base.hlsl")
            ),
            Self::NormalDepth => concat!(
                "#define DRAW_3D\n#define MATERIAL_MAPS\n#define LIGHTING\n#define NORMAL_DEPTH\n",
                include_str!("../../shaders/lighting.hlsl"),
                include_str!("../../shaders/model_material.hlsl"),
                include_str!("../../shaders/base.hlsl")
            ),
        }
    }
}

/// `MaterialMaps`の画像の数。
pub(super) const MATERIAL_MAP_NUM: usize = 6;
/// `model_material.hlsl`の最初の画像とサンプラーの番号。
const MATERIAL_MAP_TEXTURE_SLOT: u32 = 5;
const MATERIAL_MAP_SAMPLER_SLOT: u32 = 2;
/// `model_material.hlsl`の`MaterialMaps`の番号。
const MATERIAL_MAP_CONSTANTS_SLOT: u32 = 4;

/// `model_material.hlsl`の`MaterialMaps`と同じ並びの値。
type MaterialMapConstants = [[f32; 4]; 4];

/// モデルの材質の、2枚目以降の画像と、その使い方。
#[derive(Clone)]
pub(super) struct MaterialMaps {
    pub(super) constants: MaterialMapConstants,
    /// 画像と、その読み方。`model_material.hlsl`での番号の順に並ぶ。
    pub(super) textures: [(ID3D11ShaderResourceView, SamplerKey); MATERIAL_MAP_NUM],
}

/// `MaterialMaps`を使うときに、`Vertex`とは別の頂点バッファに入れる値。
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub(super) struct MapVertex {
    /// 2枚目のディフューズマップの座標。
    pub(super) sub_uv: [f32; 2],
    /// 長さが1の、接線と従法線。
    pub(super) tangent: [f32; 3],
    pub(super) binormal: [f32; 3],
}

impl MapVertex {
    pub(super) fn append_to(&self, bytes: &mut Vec<u8>) {
        let floats = (self.sub_uv.iter())
            .chain(&self.tangent)
            .chain(&self.binormal);
        bytes.extend(floats.flat_map(|value| value.to_le_bytes()));
    }
}

/// `base.hlsl`の`VertexBuffer`の番号。
const BUFFER_CONSTANTS_SLOT: u32 = 3;
/// `base.hlsl`の`SkinBones`の番号。
const SKIN_BONES_SLOT: u32 = 2;
/// `MapVertex`の頂点バッファの番号。
const MAP_VERTEX_SLOT: u32 = 2;
/// 1回に使えるボーンの数。`base.hlsl`の`BONE_NUM`と同じ。
pub(super) const BONE_NUM: usize = 54;

/// `base.hlsl`の`SkinBones`のうち、1つのボーンの行列。`BufferConstants`の最初の4つの行と同じ形。
pub(super) type BoneRows = [[f32; 4]; 4];

/// 頂点に影響するボーン。`Vertex`とは別の頂点バッファに入れる。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[repr(C)]
pub(super) struct SkinVertex {
    /// `BoneRows`の番号。
    pub(super) bones: [u8; 8],
    /// 合計が1になる影響の強さ。
    pub(super) weights: [f32; 8],
}

impl SkinVertex {
    pub(super) fn append_to(&self, bytes: &mut Vec<u8>) {
        bytes.extend(self.bones);
        bytes.extend(self.weights.iter().flat_map(|weight| weight.to_le_bytes()));
    }
}

/// 1回にまとめる頂点の数の上限。四角形で2048個に当たる。
const VERTEX_NUM: usize = 2048 * 6;
// どの`Topology`でも、`VERTEX_NUM`個ずつに分けたときに、図形の途中で分かれない。
const _: () = assert!(VERTEX_NUM.is_multiple_of(6));

/// 並べた頂点から作る図形。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Topology {
    /// 3つずつの頂点で、三角形を作る。
    Triangles,
    /// 2つずつの頂点で、太さが1画素の線分を作る。始点から終点へ進む線が、画素の中心からの縦と横の差の和が
    /// 0.5未満の範囲を出たときに、その画素を描く。
    Lines,
    /// 1つの頂点で、1画素の点を作る。
    Points,
}

impl Topology {
    /// 1つの図形に使う頂点の数。
    fn vertex_num(self) -> usize {
        match self {
            Self::Triangles => 3,
            Self::Lines => 2,
            Self::Points => 1,
        }
    }

    pub(super) fn to_d3d11(self) -> D3D_PRIMITIVE_TOPOLOGY {
        match self {
            Self::Triangles => D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            Self::Lines => D3D11_PRIMITIVE_TOPOLOGY_LINELIST,
            Self::Points => D3D11_PRIMITIVE_TOPOLOGY_POINTLIST,
        }
    }
}

/// `base.hlsl`の`Vertex`と同じ並びの頂点。
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub(crate) struct Vertex {
    /// 2D描画では、画面のX座標、Y座標、Zバッファの値と、視点からの奥行き。画素の左上の角が整数になる。
    ///
    /// 3D描画では、ビュー座標と、ワールド座標のY座標。
    position: [f32; 4],
    /// 画像の左上を(0, 0)、右下を(1, 1)とする座標。
    uv: [f32; 2],
    /// 赤、緑、青、アルファの順。
    diffuse: [u8; 4],
    /// ビュー座標での法線。長さは1。ライトの計算だけに使う。
    normal: [f32; 3],
    /// 鏡面反射光の色。赤、緑、青、使わない値の順。ライトの計算だけに使う。
    specular: [u8; 4],
}

impl Vertex {
    /// 2D描画の頂点。Zバッファの値は、描くときに設定する。
    pub(crate) fn new([x, y]: [f32; 2], uv: [f32; 2], diffuse: ColorU8) -> Self {
        Self::with_position([x, y, 0.0, 1.0], uv, diffuse)
    }

    /// Z値を持つ2D描画の頂点。`w`は、遠近に合わせて画像と色を補間するための、視点からの奥行き。
    ///
    /// `DrawState::z`が`None`の状態で描く。
    pub(super) fn new_2d_with_z(
        [x, y, z]: [f32; 3],
        w: f32,
        uv: [f32; 2],
        diffuse: ColorU8,
    ) -> Self {
        Self::with_position([x, y, z, w], uv, diffuse)
    }

    /// 3D描画の頂点。
    pub(super) fn new_3d(view_pos: VectorD, world_y: f64, uv: [f32; 2], diffuse: ColorU8) -> Self {
        let VectorD { x, y, z } = view_pos;
        Self::with_position([x, y, z, world_y].map(|value| value as f32), uv, diffuse)
    }

    fn with_position(position: [f32; 4], uv: [f32; 2], diffuse: ColorU8) -> Self {
        let ColorU8 { b, g, r, a } = diffuse;
        Self {
            position,
            uv,
            diffuse: [r, g, b, a],
            normal: [0.0; 3],
            specular: [0; 4],
        }
    }

    /// ライトの計算に使う、ビュー座標での法線と、鏡面反射光の色を加える。
    pub(super) fn with_light(mut self, normal: VectorD, specular: ColorU8) -> Self {
        let VectorD { x, y, z } = normal;
        let ColorU8 { b, g, r, a } = specular;
        self.normal = [x, y, z].map(|value| value as f32);
        self.specular = [r, g, b, a];
        self
    }

    /// 頂点バッファに書き込む内容を、`bytes`の後に加える。
    ///
    /// `position`は、`BufferConstants`の最初の4つの行列で変換する前の座標と、最後の行に掛ける値。最後の行に掛ける値は、
    /// ふつうは1にする。`normal`は変換する前の長さが1の法線。色には、描画の設定を
    /// 反映しない。変換と設定の反映は、`BufferConstants`を使って、頂点シェーダーでする。
    pub(super) fn append_to(
        position: [f32; 4],
        normal: [f32; 3],
        uv: [f32; 2],
        diffuse: ColorU8,
        specular: ColorU8,
        bytes: &mut Vec<u8>,
    ) {
        let floats = |bytes: &mut Vec<u8>, values: &[f32]| {
            bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
        };
        // `Vertex`のフィールドの順に並べる。
        floats(bytes, &position);
        floats(bytes, &uv);
        bytes.extend([diffuse.r, diffuse.g, diffuse.b, diffuse.a]);
        floats(bytes, &normal);
        bytes.extend([specular.r, specular.g, specular.b, specular.a]);
    }

    /// 2D描画の頂点の、Zバッファの値を変える。
    fn with_depth(mut self, depth: f32) -> Self {
        self.position[2] = depth;
        self
    }
}

/// 左上と右下の座標が`position`で、画像の`uv`の範囲を貼る、四角形の2つの三角形。
pub(super) fn rectangle(position: [f32; 4], uv: [f32; 4], diffuse: ColorU8) -> [Vertex; 6] {
    let [left, top, right, bottom] = position;
    let [u0, v0, u1, v1] = uv;
    let [left_top, right_top, left_bottom, right_bottom] = [
        ([left, top], [u0, v0]),
        ([right, top], [u1, v0]),
        ([left, bottom], [u0, v1]),
        ([right, bottom], [u1, v1]),
    ]
    .map(|(position, uv)| Vertex::new(position, uv, diffuse));
    [
        left_top,
        right_top,
        left_bottom,
        right_bottom,
        left_bottom,
        right_top,
    ]
}

/// まとめた図形を描く先。
pub(super) struct Destination<'a> {
    pub(super) device: &'a Device,
    pub(super) screen: &'a Screen,
    /// `screen`と一緒に使うZバッファを探す関数。必要なときだけ呼ぶ。
    pub(super) z_buffer: &'a dyn Fn() -> Option<ZBuffer>,
    /// `screen`の範囲に描く関数を受け取り、マスクを使って`screen`に描く。
    /// 描く範囲は、必要なときだけ求める。
    pub(super) with_mask: &'a WithMask<'a>,
}

/// 描く範囲を求める関数と、描く関数を受け取って描く関数。
type WithMask<'a> = dyn Fn(&dyn Fn() -> Rect, &DrawTo<'_>) -> Result<(), GraphicsError> + 'a;

/// 渡されたビューに描く関数。
type DrawTo<'a> = dyn Fn(&ID3D11RenderTargetView) -> Result<(), GraphicsError> + 'a;

/// 描く図形の頂点。
enum Source<'a> {
    /// `VERTEX_NUM`個以下の頂点。Zバッファの値は、そのまま使う。
    Vertices(&'a [Vertex]),
    Buffer(&'a BufferDraw<'a>),
}

/// 描く先。
struct Output<'a> {
    /// `None`なら、色を書き込まない。
    target_view: Option<&'a ID3D11RenderTargetView>,
    /// 2つ目の描画先。
    second_target_view: Option<&'a ID3D11RenderTargetView>,
    /// `None`なら、Zバッファを使わない。
    z_buffer: Option<&'a ZBuffer>,
    size: (u32, u32),
}

impl<'a> Output<'a> {
    /// `screen`の色だけに描く。
    fn color(screen: &'a Screen) -> Self {
        Self {
            target_view: Some(&screen.target_view),
            second_target_view: None,
            z_buffer: None,
            size: screen.size(),
        }
    }
}

/// `base.hlsl`の`Constants`と同じ並びの値。
type Constants = [[f32; 4]; 16];
/// `Constants`のうち、ブレンド画像の値の位置。3D描画の値と重なる。
const BLEND_GRAPH_CONSTANTS: std::ops::Range<usize> = 8..11;

/// `to_screen`で変換した画素の座標を、描画先の左上が(-1, 1)、右下が(1, -1)のクリップ座標にする行列。
pub(super) fn to_clip(
    to_screen: &[[f64; 4]; 4],
    (width, height): (u32, u32),
    reversed_z: bool,
) -> [[f32; 4]; 4] {
    to_screen.map(|[x, y, z, w]| {
        [
            x * 2.0 / f64::from(width) - w,
            w - y * 2.0 / f64::from(height),
            if reversed_z { w - z } else { z },
            w,
        ]
        .map(|value| value as f32)
    })
}

fn constants(state: &DrawState, size: (u32, u32), reversed_z: bool) -> Constants {
    let flag = |value: bool| f32::from(u8::from(value));
    let color = |color: [u8; 3]| {
        let [red, green, blue] = color.map(|value| f32::from(value) / 255.0);
        [red, green, blue, 0.0]
    };
    let [red, green, blue] = state
        .add_color
        .map(|value| (f64::from(value) / 255.0) as f32);
    let ([less, equal, greater], alpha_ref) = state.alpha_test;
    let shader = state.shader;

    let to_screen = match &state.three_d {
        Some(state) => state.projection_viewport.m,
        None => {
            let [x, y, origin] = state
                .transform_2d
                .map(|row| row.map(f64::from))
                .map(|[x, y, w]| [x, y, 0.0, w]);
            [x, y, [0.0; 4], origin]
        }
    };
    let [position_x, position_y, position_z, position_origin] =
        to_clip(&to_screen, size, reversed_z);
    let mut constants = [[0.0; 4]; 16];
    constants[..8].copy_from_slice(&[
        position_x,
        position_y,
        position_z,
        position_origin,
        [red, green, blue, if shader.x4 { 4.0 } else { 1.0 }],
        [
            flag(less),
            flag(equal),
            flag(greater),
            f32::from(alpha_ref) / 255.0,
        ],
        [
            flag(state.ignore_graph_color),
            flag(shader.inverse),
            flag(state.ignore_graph_alpha),
            flag(shader.mul),
        ],
        [
            flag(shader.premul_alpha),
            (state.three_d.as_ref())
                .and_then(|state| state.shadow_alpha)
                .unwrap_or_default(),
            flag(reversed_z),
            flag(shader.mul_alpha),
        ],
    ]);
    if let Some(state) = &state.three_d {
        let [[u0, u1, u2], [v0, v1, v2]] = state.texture_transform;
        let surface = &state.surface;
        let [red, green, blue] = surface.specular.unwrap_or_default();
        let [depth, height] = &state.fogs;
        let mode = |mode| [depth, height].map(|fog| flag(fog.mode == mode));
        let ([linear_x, linear_y], [square_x, square_y]) =
            (mode(FogMode::Linear), mode(FogMode::Exp2));
        constants[8..].copy_from_slice(&[
            [u0, u1, u2, flag(surface.diffuse.is_none())],
            [v0, v1, v2, flag(surface.specular.is_none())],
            surface.diffuse.unwrap_or_default(),
            [red, green, blue, 0.0],
            color(depth.color),
            color(height.color),
            [depth.base, height.base, depth.scale, height.scale],
            [linear_x, linear_y, square_x, square_y],
        ]);
    }
    constants
}

/// 頂点を画素に直す計算の誤差と、線の太さを含めるために、描く範囲に足す画素の数。
const AREA_MARGIN: f32 = 2.0;

impl DrawState {
    /// `size`の描画先のうち、`vertices`の図形が変えることのある範囲。
    fn area_of(&self, vertices: &[Vertex], size: (u32, u32)) -> Rect {
        let area = self.area_in(size);
        if self.three_d.is_some() {
            return area;
        }
        let [row_x, row_y, origin] = self.transform_2d;
        let mut bounds = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for vertex in vertices {
            let [x, y, ..] = vertex.position;
            let [x, y, w]: [f32; 3] =
                std::array::from_fn(|i| x * row_x[i] + y * row_y[i] + origin[i]);
            let (x, y) = (x / w, y / w);
            // 視点の後ろにある頂点からは、範囲を求められない。
            if !(w > 0.0 && x.is_finite() && y.is_finite()) {
                return area;
            }
            let [left, top, right, bottom] = bounds;
            bounds = [left.min(x), top.min(y), right.max(x), bottom.max(y)];
        }
        let [left, top, right, bottom] = bounds;
        // `as`は、表せない値を端の値にする。
        let bounds = Rect::new(
            (left - AREA_MARGIN) as i32,
            (top - AREA_MARGIN) as i32,
            (right + AREA_MARGIN) as i32,
            (bottom + AREA_MARGIN) as i32,
        );
        area.intersect(bounds).unwrap_or_default()
    }
}

/// 描く画像に合成する画像。
#[derive(Debug, Clone, PartialEq)]
pub(super) struct BlendTexture {
    pub(super) view: ID3D11ShaderResourceView,
    /// `BLEND_GRAPH`を定義した`base.hlsl`の、定数の最後の部分。
    pub(super) constants: [[f32; 4]; 3],
}

/// `EffectShader`の定数バッファの内容。使わない部分は0にする。
pub(super) type EffectConstants = [[f32; 4]; 16];

/// 画像を、決まった計算で加工しながら写す方法。3D描画には使えない。
pub(super) struct Effect<'a> {
    pub(super) shader: EffectShader,
    pub(super) constants: EffectConstants,
    /// 2つ目と3つ目に読む画像。シェーダーの`t1`と`t2`になる。
    pub(super) sub_textures: [Option<&'a ID3D11ShaderResourceView>; 2],
    /// シェーダーの`s1`のサンプラー。使わなければ`None`。
    pub(super) sub_sampler: Option<SamplerKey>,
    /// `t0`の画像の、画素の間の色の決め方。
    pub(super) draw_mode: DrawMode,
    pub(super) blend: CustomBlend,
}

/// 2つ目の画像を使う描き方。
#[derive(Clone, Copy)]
enum Extra<'a> {
    Effect(&'a Effect<'a>),
    /// 2D描画だけで使う。
    BlendGraph(&'a BlendTexture),
}

/// まとめて描けるかを決めるもの。
#[derive(PartialEq)]
struct Material {
    state: DrawState,
    texture: ID3D11ShaderResourceView,
    blend: Option<BlendTexture>,
}

/// 画像の一部を、大きさを変えて写す範囲。
pub(super) struct Blit<'a> {
    pub(super) texture: &'a ID3D11ShaderResourceView,
    /// `texture`の大きさ。
    pub(super) size: (u32, u32),
    /// `texture`から読む、左、上、右、下の座標。
    pub(super) source: [f64; 4],
    /// 描画先に書き込む範囲。
    pub(super) dest: Rect,
}

/// まだGPUに渡していない図形。
#[derive(Default)]
struct Pending {
    /// `vertices`が空なら`None`。
    material: Option<Material>,
    /// `DrawState::topology`の図形ごとに並ぶ。長さは`VERTEX_NUM`以下。
    vertices: Vec<Vertex>,
}

/// 一緒に使うシェーダー。
#[derive(Clone)]
struct Shaders {
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    input_layout: ID3D11InputLayout,
}

/// 図形をまとめて描くための資源。
pub(super) struct Batch {
    shaders_2d: Shaders,
    shaders_3d: Shaders,
    /// 最初に使うときに作る。
    shaders_blend_graph: OnceCell<Shaders>,
    /// 最初に使うときに作る、3D描画のシェーダー。
    lazy_shaders: RefCell<HashMap<LazyShader, Shaders>>,
    /// 最初に使うときに作る、頂点バッファから描く3D描画のシェーダー。
    buffer_shaders: RefCell<HashMap<BufferShader, Shaders>>,
    /// 1画素の白い画像。
    white: ID3D11ShaderResourceView,
    constants: ID3D11Buffer,
    effect_constants: ID3D11Buffer,
    lighting_constants: ID3D11Buffer,
    /// `BufferConstants`の値。
    buffer_constants: ID3D11Buffer,
    /// `BONE_NUM`個の`BoneRows`。機能レベル10.0以上で、最初に使うときに作る。
    bone_constants: OnceCell<ID3D11Buffer>,
    /// `MaterialMapConstants`の値。最初に使うときに作る。
    map_constants: OnceCell<ID3D11Buffer>,
    shadow_constants: ID3D11Buffer,
    /// `lighting_constants`と`shadow_constants`の内容。まだ書き込んでいなければ`None`。
    lighting: RefCell<Option<Lighting>>,
    /// `VERTEX_NUM`個の頂点が入る。
    vertices: ID3D11Buffer,
    /// `vertices`のうち、最後に捨ててから書き込んだ頂点の数。
    used_vertices: Cell<usize>,
    blend_states: RefCell<HashMap<BlendKey, ID3D11BlendState>>,
    samplers: RefCell<HashMap<SamplerKey, ID3D11SamplerState>>,
    /// 最初に使うときに作る。
    effect_shaders: RefCell<HashMap<EffectShader, ID3D11PixelShader>>,
    rasterizers: RefCell<HashMap<(RasterizerKey, Topology), ID3D11RasterizerState>>,
    depth_states: RefCell<HashMap<DepthKey, ID3D11DepthStencilState>>,
    pending: RefCell<Pending>,
    draw_call_count: Cell<u32>,
}

impl Shaders {
    /// `source`は、`Vertex`を受け取るシェーダー。
    fn new(device: &Device, source: &str) -> Result<Self, GraphicsError> {
        Self::with_elements(device, source, &[])
    }

    /// 頂点バッファから描くシェーダーを作る。`Vertex`のほかに、必要なら`SkinVertex`と`MapVertex`を受け取る。
    fn for_buffer(device: &Device, shader: BufferShader) -> Result<Self, GraphicsError> {
        let mut elements = Vec::new();
        if shader.skinning {
            elements.extend(Self::skin_elements());
        }
        if shader.maps {
            elements.extend(Self::map_elements());
        }
        Self::with_elements(device, &shader.source(), &elements)
    }

    /// `MapVertex`の並び。
    fn map_elements() -> [D3D11_INPUT_ELEMENT_DESC; 3] {
        const FLOAT3: DXGI_FORMAT = DXGI_FORMAT_R32G32B32_FLOAT;
        [
            (
                s!("TEXCOORD"),
                1,
                DXGI_FORMAT_R32G32_FLOAT,
                std::mem::offset_of!(MapVertex, sub_uv),
            ),
            (
                s!("TANGENT"),
                0,
                FLOAT3,
                std::mem::offset_of!(MapVertex, tangent),
            ),
            (
                s!("BINORMAL"),
                0,
                FLOAT3,
                std::mem::offset_of!(MapVertex, binormal),
            ),
        ]
        .map(|(name, index, format, offset)| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            SemanticIndex: index,
            Format: format,
            InputSlot: MAP_VERTEX_SLOT,
            AlignedByteOffset: offset as u32,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            ..Default::default()
        })
    }

    /// `SkinVertex`の並び。
    fn skin_elements() -> [D3D11_INPUT_ELEMENT_DESC; 4] {
        let bones = std::mem::offset_of!(SkinVertex, bones);
        let weights = std::mem::offset_of!(SkinVertex, weights);
        let half = 4 * size_of::<f32>();
        const BONES: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UINT;
        const WEIGHTS: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
        [
            (s!("BLENDINDICES"), 0, BONES, bones),
            (s!("BLENDINDICES"), 1, BONES, bones + 4),
            (s!("BLENDWEIGHT"), 0, WEIGHTS, weights),
            (s!("BLENDWEIGHT"), 1, WEIGHTS, weights + half),
        ]
        .map(|(name, index, format, offset)| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            SemanticIndex: index,
            Format: format,
            InputSlot: 1,
            AlignedByteOffset: offset as u32,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            ..Default::default()
        })
    }

    /// `extra`は、`Vertex`に加えて受け取るもの。
    fn with_elements(
        device: &Device,
        source: &str,
        extra: &[D3D11_INPUT_ELEMENT_DESC],
    ) -> Result<Self, GraphicsError> {
        let vertex_code = shader::compile(source, Stage::Vertex, device.feature_level)?;
        let pixel_code = shader::compile(source, Stage::Pixel, device.feature_level)?;
        let elements = [
            (
                s!("POSITION"),
                DXGI_FORMAT_R32G32B32A32_FLOAT,
                std::mem::offset_of!(Vertex, position),
            ),
            (
                s!("TEXCOORD"),
                DXGI_FORMAT_R32G32_FLOAT,
                std::mem::offset_of!(Vertex, uv),
            ),
            (
                s!("COLOR"),
                DXGI_FORMAT_R8G8B8A8_UNORM,
                std::mem::offset_of!(Vertex, diffuse),
            ),
            (
                s!("NORMAL"),
                DXGI_FORMAT_R32G32B32_FLOAT,
                std::mem::offset_of!(Vertex, normal),
            ),
            (
                s!("SPECULAR"),
                DXGI_FORMAT_R8G8B8A8_UNORM,
                std::mem::offset_of!(Vertex, specular),
            ),
        ]
        .map(|(name, format, offset)| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            Format: format,
            AlignedByteOffset: offset as u32,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            ..Default::default()
        });
        let elements = [&elements, extra].concat();
        let mut vertex = None;
        let mut input_layout = None;
        // SAFETY: 設定の構造体と、それが指すデータは、呼び出しの間有効である。
        // 入力レイアウトは、コンパイルした頂点シェーダーの入力と一致する。
        unsafe {
            let device = &device.device;
            device
                .CreateVertexShader(&vertex_code, None, Some(&mut vertex))
                .os("CreateVertexShader")?;
            device
                .CreateInputLayout(&elements, &vertex_code, Some(&mut input_layout))
                .os("CreateInputLayout")?;
        }
        Ok(Self {
            vertex: required(vertex, "CreateVertexShader")?,
            pixel: create_pixel_shader(device, &pixel_code)?,
            input_layout: required(input_layout, "CreateInputLayout")?,
        })
    }
}

impl Batch {
    /// 1画素の白い画像。
    pub(super) fn white(&self) -> &ID3D11ShaderResourceView {
        &self.white
    }

    pub(super) fn new(device: &Device) -> Result<Self, GraphicsError> {
        Ok(Self {
            shaders_2d: Shaders::new(device, SHADER)?,
            shaders_3d: Shaders::new(device, SHADER_3D)?,
            shaders_blend_graph: OnceCell::new(),
            lazy_shaders: RefCell::default(),
            buffer_shaders: RefCell::default(),
            white: create_white(device)?,
            constants: create_buffer(
                device,
                size_of::<Constants>(),
                D3D11_BIND_CONSTANT_BUFFER,
                false,
            )?,
            effect_constants: create_buffer(
                device,
                size_of::<EffectConstants>(),
                D3D11_BIND_CONSTANT_BUFFER,
                false,
            )?,
            lighting_constants: create_buffer(
                device,
                size_of::<LightingConstants>(),
                D3D11_BIND_CONSTANT_BUFFER,
                false,
            )?,
            buffer_constants: create_buffer(
                device,
                size_of::<BufferConstants>(),
                D3D11_BIND_CONSTANT_BUFFER,
                false,
            )?,
            bone_constants: OnceCell::new(),
            map_constants: OnceCell::new(),
            shadow_constants: create_buffer(
                device,
                size_of::<ShadowConstants>(),
                D3D11_BIND_CONSTANT_BUFFER,
                false,
            )?,
            lighting: RefCell::default(),
            vertices: create_buffer(
                device,
                size_of::<Vertex>() * VERTEX_NUM,
                D3D11_BIND_VERTEX_BUFFER,
                true,
            )?,
            // 最初の書き込みで、以前の内容を捨てさせる。
            used_vertices: Cell::new(VERTEX_NUM),
            blend_states: RefCell::default(),
            samplers: RefCell::default(),
            effect_shaders: RefCell::default(),
            rasterizers: RefCell::default(),
            depth_states: RefCell::default(),
            pending: RefCell::default(),
            draw_call_count: Cell::new(0),
        })
    }

    fn shaders_blend_graph(&self, device: &Device) -> Result<&Shaders, GraphicsError> {
        if let Some(shaders) = self.shaders_blend_graph.get() {
            return Ok(shaders);
        }
        let shaders = Shaders::new(device, SHADER_BLEND_GRAPH)?;
        Ok(self.shaders_blend_graph.get_or_init(|| shaders))
    }

    /// `Surface::lighting`を使う図形の、ライトの計算の値を設定する。図形を追加する前に呼ぶ。
    ///
    /// 値が変わるなら、前の値を使う図形を、先に`destination`に描く。
    pub(super) fn set_lighting(
        &self,
        destination: &Destination<'_>,
        lighting: &Lighting,
    ) -> Result<(), GraphicsError> {
        if self.lighting.borrow().as_ref() == Some(lighting) {
            return Ok(());
        }
        let mut pending = self.pending.borrow_mut();
        let uses_lighting = (pending.material.as_ref())
            .and_then(|material| material.state.three_d.as_ref())
            .is_some_and(|state| state.surface.lighting.is_some());
        if uses_lighting {
            self.flush(&mut pending, destination)?;
        }
        let context = &destination.device.context;
        let data = lighting.constants.as_ptr().cast();
        // SAFETY: それぞれのバッファは`context`と同じデバイスで作り、書き込む配列と同じ大きさである。
        unsafe {
            context.UpdateSubresource(&self.lighting_constants, 0, None, data, 0, 0);
            if let Some(shadow) = &lighting.shadow {
                let data = shadow.constants.as_ptr().cast();
                context.UpdateSubresource(&self.shadow_constants, 0, None, data, 0, 0);
            }
        }
        self.lighting.replace(Some(lighting.clone()));
        Ok(())
    }

    /// `set_lighting`で設定した値が、シャドウマップを持っているか。
    #[cfg(feature = "testing")]
    pub(super) fn holds_shadow_map(&self) -> bool {
        (self.lighting.borrow().as_ref()).is_some_and(|lighting| lighting.shadow.is_some())
    }

    /// `set_lighting`で設定した値を忘れ、値が持つシャドウマップを解放する。
    ///
    /// 追加された図形が使うことがあるため、先に`render`を呼ぶ。
    pub(super) fn clear_lighting(&self) {
        self.lighting.replace(None);
    }

    /// 図形を追加する。状態か画像が直前と違うか、上限に達したら、先にある分を`destination`に描く。
    ///
    /// `vertices`には、`state.topology`の図形ごとに頂点を並べる。`blend`は、2D描画の画像に合成する画像。
    /// `separately`なら、ほかの図形とまとめずに、すぐに描く。
    pub(super) fn push(
        &self,
        destination: &Destination<'_>,
        state: &DrawState,
        texture: &ID3D11ShaderResourceView,
        blend: Option<&BlendTexture>,
        vertices: &[Vertex],
        separately: bool,
    ) -> Result<(), GraphicsError> {
        debug_assert!(blend.is_none() || state.three_d.is_none());
        debug_assert!(vertices.len().is_multiple_of(state.topology.vertex_num()));
        if state.area_in(destination.screen.size()).is_empty() {
            return Ok(());
        }
        // Z値は頂点に書き込むので、違っていてもまとめる。
        let mut state = *state;
        let z = state.z.take();
        let with_depth = |vertex: &Vertex| {
            if state.three_d.is_some() {
                return *vertex;
            }
            let z = z.unwrap_or(vertex.position[2]);
            vertex.with_depth(destination.device.depth(z))
        };
        let material = || Material {
            state,
            texture: texture.clone(),
            blend: blend.cloned(),
        };
        if separately {
            self.render(destination)?;
            let vertices: Vec<_> = vertices.iter().map(with_depth).collect();
            return self.draw_material(destination, &material(), &vertices);
        }
        for vertices in vertices.chunks(VERTEX_NUM) {
            let mut pending = self.pending.borrow_mut();
            let same_material = pending.material.as_ref().is_some_and(|last| {
                last.state == state && last.texture == *texture && last.blend.as_ref() == blend
            });
            if !same_material || pending.vertices.len() + vertices.len() > VERTEX_NUM {
                self.flush(&mut pending, destination)?;
                pending.material = Some(material());
            }
            pending.vertices.extend(vertices.iter().map(with_depth));
        }
        Ok(())
    }

    /// 追加された図形を、`destination`に描く。失敗しても、追加された図形は残らない。
    pub(super) fn render(&self, destination: &Destination<'_>) -> Result<(), GraphicsError> {
        self.flush(&mut self.pending.borrow_mut(), destination)
    }

    /// 追加された図形を、描かずに捨てる。
    pub(super) fn discard(&self) {
        self.pending.take();
    }

    /// GPUに描画を命令した回数を返し、0に戻す。
    pub(super) fn take_draw_call_count(&self) -> u32 {
        self.draw_call_count.take()
    }

    fn flush(
        &self,
        pending: &mut Pending,
        destination: &Destination<'_>,
    ) -> Result<(), GraphicsError> {
        let Some(material) = pending.material.take() else {
            return Ok(());
        };
        let result = self.draw_material(destination, &material, &pending.vertices);
        pending.vertices.clear();
        result
    }

    /// `material`の図形を、`destination`に描く。上限より多い頂点は分けて描くが、マスクは1回だけ使う。
    fn draw_material(
        &self,
        destination: &Destination<'_>,
        Material {
            state,
            texture,
            blend,
        }: &Material,
        vertices: &[Vertex],
    ) -> Result<(), GraphicsError> {
        let z_buffer = state.depth.and_then(|_| (destination.z_buffer)());
        let size = destination.screen.size();
        (destination.with_mask)(&|| state.area_of(vertices, size), &|target_view| {
            let output = Output {
                target_view: Some(target_view),
                second_target_view: None,
                z_buffer: z_buffer.as_ref(),
                size,
            };
            for vertices in vertices.chunks(VERTEX_NUM) {
                self.draw(
                    destination.device,
                    &output,
                    state,
                    texture.clone(),
                    blend.as_ref().map(Extra::BlendGraph),
                    Source::Vertices(vertices),
                )?;
                self.draw_call_count
                    .set(self.draw_call_count.get().saturating_add(1));
            }
            Ok(())
        })
    }

    /// `texture`の画素を、アルファも含めてそのまま`screen`に写す。
    ///
    /// `source`は`texture`の大きさの範囲、`(x, y)`は`screen`に写す左上の位置。どちらもはみ出してはならない。
    /// 追加された図形より先に描くため、先に`render`を呼ぶ。
    pub(super) fn copy(
        &self,
        device: &Device,
        screen: &Screen,
        (x, y): (i32, i32),
        texture: &ID3D11ShaderResourceView,
        size: (u32, u32),
        source: Rect,
    ) -> Result<(), GraphicsError> {
        let (width, height) = (source.width() as i32, source.height() as i32);
        let blit = Blit {
            texture,
            size,
            source: [source.left, source.top, source.right, source.bottom].map(f64::from),
            dest: Rect::new(x, y, x + width, y + height),
        };
        self.blit(device, screen, &blit, None)
    }

    /// `blit`の画素を、`effect`で加工して`screen`に写す。
    ///
    /// `blit.dest`は`screen`からはみ出してはならない。その画素の中心に当たる`texture`の位置も、はみ出してはならない。
    /// 追加された図形より先に描くため、先に`render`を呼ぶ。
    pub(super) fn copy_with(
        &self,
        device: &Device,
        screen: &Screen,
        blit: &Blit<'_>,
        effect: &Effect<'_>,
    ) -> Result<(), GraphicsError> {
        self.blit(device, screen, blit, Some(effect))
    }

    fn blit(
        &self,
        device: &Device,
        screen: &Screen,
        blit: &Blit<'_>,
        effect: Option<&Effect<'_>>,
    ) -> Result<(), GraphicsError> {
        let Rect {
            left,
            top,
            right,
            bottom,
        } = blit.dest;
        let (width, height) = blit.size;
        let [u0, v0, u1, v1] = blit.source;
        let (width, height) = (f64::from(width), f64::from(height));
        let vertices = rectangle(
            [left, top, right, bottom].map(|value| value as f32),
            [u0 / width, v0 / height, u1 / width, v1 / height].map(|value| value as f32),
            ColorU8::new(255, 255, 255, 255),
        );
        let mut state = DrawState::copy();
        if let Some(effect) = effect {
            state.blend.blend = effect.blend;
            state.sampler.draw_mode = effect.draw_mode;
            state.sampler.largest_mip_map = true;
        }
        let output = Output::color(screen);
        let extra = effect.map(Extra::Effect);
        self.draw(
            device,
            &output,
            &state,
            blit.texture.clone(),
            extra,
            Source::Vertices(&vertices),
        )
    }

    /// `screen`の`rect`を`color`にし、`z_buffer`の同じ範囲を、組になっているZ値(手前が0、奥が1)にする。
    ///
    /// `rect`は`screen`の内側になければならない。`color`が`None`なら、色は変えない。
    /// 追加された図形より先に描くため、先に`render`を呼ぶ。
    ///
    /// `ClearView`は、対応していないドライバーでは失敗を知らせずに何もしないため、使わない。
    pub(super) fn fill(
        &self,
        device: &Device,
        screen: &Screen,
        rect: Rect,
        color: Option<ColorU8>,
        z_buffer: Option<(&ZBuffer, f32)>,
    ) -> Result<(), GraphicsError> {
        let position = [rect.left, rect.top, rect.right, rect.bottom].map(|value| value as f32);
        let depth = device.depth(z_buffer.map_or(0.0, |(_, depth)| depth));
        let vertices = rectangle(position, [0.0, 0.0, 1.0, 1.0], color.unwrap_or_default())
            .map(|vertex| vertex.with_depth(depth));
        let output = Output {
            target_view: color.map(|_| &screen.target_view),
            second_target_view: None,
            z_buffer: z_buffer.map(|(z_buffer, _)| z_buffer),
            size: screen.size(),
        };
        let mut state = DrawState::copy();
        state.depth = Some(DepthKey {
            cmp_type: CmpType::Always,
            write: true,
        });
        self.draw(
            device,
            &output,
            &state,
            self.white.clone(),
            None,
            Source::Vertices(&vertices),
        )
    }

    /// `extra`は、2D描画の`state`と、`Source::Buffer`は3D描画の`state`とだけ組み合わせる。
    fn draw(
        &self,
        device: &Device,
        output: &Output<'_>,
        state: &DrawState,
        texture: ID3D11ShaderResourceView,
        extra: Option<Extra<'_>>,
        source: Source<'_>,
    ) -> Result<(), GraphicsError> {
        let (effect, blend) = match extra {
            Some(Extra::Effect(effect)) => (Some(effect), None),
            Some(Extra::BlendGraph(blend)) => (None, Some(blend)),
            None => (None, None),
        };
        let effect_shader = effect
            .map(|effect| {
                cached(device, &self.effect_shaders, effect.shader, |shader| {
                    create_pixel_shader(device, &shader.compile(device.feature_level)?)
                })
            })
            .transpose()?;
        let [sub_texture, third_texture] = effect
            .map_or([blend.map(|blend| &blend.view), None], |effect| {
                effect.sub_textures
            })
            .map(Option::<&_>::cloned);
        let blend_state = cached(device, &self.blend_states, state.blend, |key| {
            create_blend_state(device, key)
        })?;
        let sampler = cached(device, &self.samplers, state.sampler, |key| {
            create_sampler(device, key)
        })?;
        let rasterizer_key = (state.rasterizer, state.topology);
        let rasterizer = cached(device, &self.rasterizers, rasterizer_key, |key| {
            create_rasterizer(device, key)
        })?;
        let (z_view, z_state) = match (output.z_buffer, state.depth) {
            (Some(z_buffer), Some(key)) => {
                let state = cached(device, &self.depth_states, key, |key| {
                    create_depth_state(device, key)
                })?;
                (Some(&z_buffer.view), Some(state))
            }
            _ => (None, None),
        };
        let lighting = (state.three_d.as_ref()).and_then(|state| state.surface.lighting);
        let lazy_shader = match &state.three_d {
            Some(state) if state.shadow_alpha.is_some() => Some(LazyShader::ShadowMap),
            Some(State3d {
                effect: Some(effect),
                ..
            }) => Some(LazyShader::Effect(*effect)),
            _ => lighting.map(LazyShader::Lighting),
        };
        let lazy_shaders = match (&source, lazy_shader) {
            (Source::Buffer(draw), shader) => {
                let key = BufferShader {
                    shader,
                    skinning: draw.bones.is_some(),
                    maps: draw.maps.is_some(),
                };
                Some(cached(device, &self.buffer_shaders, key, |key| {
                    Shaders::for_buffer(device, key)
                })?)
            }
            (Source::Vertices(_), Some(shader)) => {
                Some(cached(device, &self.lazy_shaders, shader, |shader| {
                    Shaders::new(device, shader.source())
                })?)
            }
            (Source::Vertices(_), None) => None,
        };
        let shaders = match (&lazy_shaders, &state.three_d, blend) {
            (Some(shaders), ..) => shaders,
            (None, Some(_), _) => &self.shaders_3d,
            (None, None, Some(_)) => self.shaders_blend_graph(device)?,
            (None, None, None) => &self.shaders_2d,
        };
        let (pixel_shader, pixel_constants) = match &effect_shader {
            Some(shader) => (shader, &self.effect_constants),
            None => (&shaders.pixel, &self.constants),
        };
        let shadow_maps = match (lighting, &*self.lighting.borrow()) {
            (Some(LightingMode::PixelShadow), Some(lighting)) => {
                lighting.shadow.as_ref().map(|shadow| shadow.maps.clone())
            }
            _ => None,
        };
        let [shadow_map0, shadow_map1, shadow_map2] = shadow_maps.unwrap_or_default();
        let shadow_sampler = SamplerKey {
            draw_mode: DrawMode::Bilinear,
            ..DrawState::copy().sampler
        };
        let sub_sampler = effect
            .and_then(|effect| effect.sub_sampler)
            .unwrap_or(shadow_sampler);
        let sub_sampler = cached(device, &self.samplers, sub_sampler, |key| {
            create_sampler(device, key)
        })?;
        let written;
        let (geometry, buffer_draw) = match source {
            Source::Vertices(vertices) => {
                written = self.write_vertices(device, state.topology, vertices)?;
                (&written, None)
            }
            Source::Buffer(draw) => (draw.geometry, Some(draw)),
        };
        let bones = match buffer_draw.and_then(|draw| draw.bones) {
            Some(bones) => Some((self.bone_constants(device)?, bone_rows(bones))),
            None => None,
        };

        let maps = match buffer_draw.and_then(|draw| draw.maps) {
            Some((maps, vertices)) => {
                let mut samplers = [const { None }; MATERIAL_MAP_NUM];
                for (sampler, (_, key)) in samplers.iter_mut().zip(&maps.textures) {
                    *sampler = Some(cached(device, &self.samplers, *key, |key| {
                        create_sampler(device, key)
                    })?);
                }
                let views = maps.textures.each_ref().map(|(view, _)| Some(view.clone()));
                let buffer = self.map_constants(device)?;
                Some((buffer, maps, vertices, views, samplers))
            }
            None => None,
        };

        let mut constants = constants(state, output.size, device.reversed_z);
        if let Some(blend) = blend {
            constants[BLEND_GRAPH_CONSTANTS].copy_from_slice(&blend.constants);
        }
        let scissor = scissor_rect(state.area_in(output.size));
        let target_views =
            [output.target_view, output.second_target_view].map(|view| view.cloned());
        let target_views = match &target_views {
            [first, None] => std::slice::from_ref(first),
            views => views,
        };
        let context = &device.context;
        // SAFETY: 資源はすべて同じデバイスで作った。配列と定数は、呼び出しの間有効である。
        // `constants`、`effect.constants`、`draw.constants`、`maps.constants`、`bones`の行は、それぞれの定数バッファと同じ大きさである。頂点バッファの内容は、`Shaders`の入力レイアウトと同じ並びである。
        unsafe {
            context.UpdateSubresource(&self.constants, 0, None, constants.as_ptr().cast(), 0, 0);
            if let Some(effect) = effect {
                let data = effect.constants.as_ptr().cast();
                context.UpdateSubresource(&self.effect_constants, 0, None, data, 0, 0);
            }
            if let Some(draw) = buffer_draw {
                let data = draw.constants.as_ptr().cast();
                context.UpdateSubresource(&self.buffer_constants, 0, None, data, 0, 0);
                let buffer = Some(self.buffer_constants.clone());
                context.VSSetConstantBuffers(BUFFER_CONSTANTS_SLOT, Some(&[buffer]));
            }
            if let Some((buffer, rows)) = bones {
                context.UpdateSubresource(buffer, 0, None, rows.as_ptr().cast(), 0, 0);
                context.VSSetConstantBuffers(SKIN_BONES_SLOT, Some(&[Some(buffer.clone())]));
            }
            context.IASetInputLayout(&shaders.input_layout);
            context.VSSetShader(&shaders.vertex, None);
            let lighting_constants = Some(self.lighting_constants.clone());
            context.VSSetConstantBuffers(
                0,
                Some(&[Some(self.constants.clone()), lighting_constants.clone()]),
            );
            context.PSSetShader(pixel_shader, None);
            context.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(pixel_constants.clone()),
                    lighting_constants,
                    Some(self.shadow_constants.clone()),
                ]),
            );
            // 使わない段のシェーダーを、残っていれば外す。
            context.HSSetShader(None, None);
            context.DSSetShader(None, None);
            context.GSSetShader(None, None);
            // 以前の描画先を画像として使えるように、画像より先に描画先を替える。
            context.OMSetRenderTargets(Some(target_views), z_view);
            let textures = [
                Some(texture),
                sub_texture,
                // `Effect`とシャドウマップは、同時に使わない。
                third_texture.or(shadow_map0),
                shadow_map1,
                shadow_map2,
            ];
            context.PSSetShaderResources(0, Some(&textures));
            context.PSSetSamplers(0, Some(&[Some(sampler), Some(sub_sampler)]));
            if let Some((buffer, maps, vertices, views, samplers)) = &maps {
                let data = maps.constants.as_ptr().cast();
                context.UpdateSubresource(*buffer, 0, None, data, 0, 0);
                let buffer = Some((*buffer).clone());
                context.PSSetConstantBuffers(MATERIAL_MAP_CONSTANTS_SLOT, Some(&[buffer]));
                context.PSSetShaderResources(MATERIAL_MAP_TEXTURE_SLOT, Some(views));
                context.PSSetSamplers(MATERIAL_MAP_SAMPLER_SLOT, Some(samplers));
                let (vertices, stride) = (Some((*vertices).clone()), size_of::<MapVertex>() as u32);
                context.IASetVertexBuffers(
                    MAP_VERTEX_SLOT,
                    1,
                    Some(&vertices),
                    Some(&stride),
                    Some(&0),
                );
            }
            context.RSSetState(&rasterizer);
            context.RSSetViewports(Some(&[viewport(output.size)]));
            context.RSSetScissorRects(Some(&[scissor]));
            context.OMSetBlendState(&blend_state, None, u32::MAX);
            context.OMSetDepthStencilState(z_state.as_ref(), 0);
            geometry.draw(context);
            // 画像を描画先にする処理のために、画像の結び付きを残さない。
            context.PSSetShaderResources(0, Some(&[const { None }; 5]));
            if maps.is_some() {
                let no_views = [const { None }; MATERIAL_MAP_NUM];
                context.PSSetShaderResources(MATERIAL_MAP_TEXTURE_SLOT, Some(&no_views));
                context.IASetVertexBuffers(MAP_VERTEX_SLOT, 1, Some(&None), Some(&0), Some(&0));
            }
        }
        Ok(())
    }

    fn bone_constants(&self, device: &Device) -> Result<&ID3D11Buffer, GraphicsError> {
        if let Some(buffer) = self.bone_constants.get() {
            return Ok(buffer);
        }
        let bytes = size_of::<[BoneRows; BONE_NUM]>();
        let buffer = create_buffer(device, bytes, D3D11_BIND_CONSTANT_BUFFER, false)?;
        Ok(self.bone_constants.get_or_init(|| buffer))
    }

    fn map_constants(&self, device: &Device) -> Result<&ID3D11Buffer, GraphicsError> {
        if let Some(buffer) = self.map_constants.get() {
            return Ok(buffer);
        }
        let bytes = size_of::<MaterialMapConstants>();
        let buffer = create_buffer(device, bytes, D3D11_BIND_CONSTANT_BUFFER, false)?;
        Ok(self.map_constants.get_or_init(|| buffer))
    }

    /// 頂点をバッファに書き込み、それを描く並びを返す。
    fn write_vertices(
        &self,
        device: &Device,
        topology: Topology,
        vertices: &[Vertex],
    ) -> Result<Geometry, GraphicsError> {
        assert!(vertices.len() <= VERTEX_NUM);
        // GPUが使っているかもしれない部分を避けて書き込む。空きがなければ、新しい領域を使う。
        let used = self.used_vertices.get();
        let (start, map_type) = if used + vertices.len() <= VERTEX_NUM {
            (used, D3D11_MAP_WRITE_NO_OVERWRITE)
        } else {
            (0, D3D11_MAP_WRITE_DISCARD)
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: バッファは書き込める設定で、`VERTEX_NUM`個の頂点が入り、書き込む範囲はその中に収まる。
        // `NO_OVERWRITE`では、以前に書き込んだ範囲に触れない。
        unsafe {
            device
                .context
                .Map(&self.vertices, 0, map_type, 0, Some(&mut mapped))
                .os("Map")?;
            std::ptr::copy_nonoverlapping(
                vertices.as_ptr(),
                mapped.pData.cast::<Vertex>().add(start),
                vertices.len(),
            );
            device.context.Unmap(&self.vertices, 0);
        }
        self.used_vertices.set(start + vertices.len());
        Ok(Geometry {
            vertices: Some((self.vertices.clone(), size_of::<Vertex>() as u32)),
            skin: None,
            indices: None,
            primitive_topology: topology.to_d3d11(),
            topology,
            num: vertices.len() as u32,
            start: start as u32,
            base_vertex: 0,
        })
    }
}

/// `bones`を、定数バッファと同じ大きさにする。余りは0にし、`BONE_NUM`を超える分は使わない。
fn bone_rows(bones: &[BoneRows]) -> Vec<BoneRows> {
    let mut rows = vec![BoneRows::default(); BONE_NUM];
    for (row, bone) in rows.iter_mut().zip(bones) {
        *row = *bone;
    }
    rows
}

/// `size`の描画先の全体。
fn viewport((width, height): (u32, u32)) -> D3D11_VIEWPORT {
    D3D11_VIEWPORT {
        TopLeftX: 0.0,
        TopLeftY: 0.0,
        Width: width as f32,
        Height: height as f32,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    }
}

fn scissor_rect(area: Rect) -> RECT {
    RECT {
        left: area.left,
        top: area.top,
        right: area.right,
        bottom: area.bottom,
    }
}

/// 1つのキャッシュに残す状態やシェーダーの数の上限。
///
/// Direct3D 11は、同時に持てる状態の数を種類ごとに4096個に制限する。Z値をずらす量などは値の種類が多く、
/// すべてを残すと、この制限を超えることがある。
const CACHE_NUM: usize = 256;

/// `cache`から値を返す。なければ`create`で作り、`cache`に残す。上限に達していれば、先に空にする。
fn cached<K: Copy + Eq + Hash, V: Clone>(
    device: &Device,
    cache: &RefCell<HashMap<K, V>>,
    key: K,
    create: impl FnOnce(K) -> Result<V, GraphicsError>,
) -> Result<V, GraphicsError> {
    let mut cache = cache.borrow_mut();
    if let Some(value) = cache.get(&key) {
        return Ok(value.clone());
    }
    if cache.len() >= CACHE_NUM {
        cache.clear();
        // Direct3D 11は、参照がなくなったものをすぐには破棄しない。`Flush`を呼ぶまで、制限の数に含まれる。
        // SAFETY: 引数はなく、デバイスのコンテキストは有効である。
        unsafe { device.context.Flush() };
    }
    let value = create(key)?;
    cache.insert(key, value.clone());
    Ok(value)
}

pub(super) fn create_pixel_shader(
    device: &Device,
    code: &[u8],
) -> Result<ID3D11PixelShader, GraphicsError> {
    let mut shader = None;
    // SAFETY: `code`は、呼び出しの間有効である。内容は、Direct3D 11が検査する。`shader`は書き込み可能である。
    unsafe {
        device
            .device
            .CreatePixelShader(code, None, Some(&mut shader))
    }
    .os("CreatePixelShader")?;
    Ok(required(shader, "CreatePixelShader")?)
}

/// 1画素の白い画像を作る。
fn create_white(device: &Device) -> Result<ID3D11ShaderResourceView, GraphicsError> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: 1,
        Height: 1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let pixel = [255_u8; 4];
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixel.as_ptr().cast(),
        SysMemPitch: size_of_val(&pixel) as u32,
        SysMemSlicePitch: 0,
    };
    let mut texture = None;
    let mut view = None;
    // SAFETY: `data`は、1画素の大きさのデータを指し、呼び出しの間有効である。
    // ビューは、同じデバイスで作り、シェーダーから参照できる設定にしたテクスチャに作る。
    unsafe {
        device
            .device
            .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
            .os("CreateTexture2D")?;
        let texture = required(texture, "CreateTexture2D")?;
        device
            .device
            .CreateShaderResourceView(&texture, None, Some(&mut view))
            .os("CreateShaderResourceView")?;
    }
    Ok(required(view, "CreateShaderResourceView")?)
}

/// 内容が`data`で、後から変えないバッファを作る。空か、4GiB以上なら`Error`を返す。
pub(super) fn create_buffer_with_data(
    device: &Device,
    data: &[u8],
    bind: D3D11_BIND_FLAG,
) -> Result<ID3D11Buffer, GraphicsError> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: (data.len().try_into())
            .map_err(|_| OsError::new("CreateBuffer", E_INVALIDARG))?,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: bind.0 as u32,
        ..Default::default()
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: data.as_ptr().cast(),
        ..Default::default()
    };
    let mut buffer = None;
    // SAFETY: `desc`は有効で、`data`は`desc`の大きさと同じ長さのデータを指し、呼び出しの間有効である。
    // `buffer`は書き込み可能である。
    unsafe {
        device
            .device
            .CreateBuffer(&desc, Some(&data), Some(&mut buffer))
    }
    .os("CreateBuffer")?;
    Ok(required(buffer, "CreateBuffer")?)
}

/// `bytes`バイトのバッファを作る。4GiB以上なら`Error`を返す。`dynamic`なら、CPUから`Map`で書き込めるようにする。
pub(super) fn create_buffer(
    device: &Device,
    bytes: usize,
    bind: D3D11_BIND_FLAG,
    dynamic: bool,
) -> Result<ID3D11Buffer, GraphicsError> {
    let (usage, access) = if dynamic {
        (D3D11_USAGE_DYNAMIC, D3D11_CPU_ACCESS_WRITE.0 as u32)
    } else {
        (D3D11_USAGE_DEFAULT, 0)
    };
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes
            .try_into()
            .map_err(|_| OsError::new("CreateBuffer", E_INVALIDARG))?,
        Usage: usage,
        BindFlags: bind.0 as u32,
        CPUAccessFlags: access,
        ..Default::default()
    };
    let mut buffer = None;
    // SAFETY: `desc`は有効で、`buffer`は書き込み可能である。
    unsafe { device.device.CreateBuffer(&desc, None, Some(&mut buffer)) }.os("CreateBuffer")?;
    Ok(required(buffer, "CreateBuffer")?)
}

fn create_blend_state(device: &Device, key: BlendKey) -> Result<ID3D11BlendState, GraphicsError> {
    let mut desc = D3D11_BLEND_DESC::default();
    // `IndependentBlendEnable`が偽なら、最初の要素だけが使われる。
    desc.RenderTarget[0] = key.blend.to_d3d11(key.write_alpha);
    let mut state = None;
    // SAFETY: `desc`は有効で、`state`は書き込み可能である。
    unsafe { device.device.CreateBlendState(&desc, Some(&mut state)) }.os("CreateBlendState")?;
    Ok(required(state, "CreateBlendState")?)
}

fn create_rasterizer(
    device: &Device,
    (key, topology): (RasterizerKey, Topology),
) -> Result<ID3D11RasterizerState, GraphicsError> {
    let desc = D3D11_RASTERIZER_DESC {
        FillMode: if key.wire_frame {
            D3D11_FILL_WIREFRAME
        } else {
            D3D11_FILL_SOLID
        },
        // 既定では、時計回りが表になる。
        CullMode: match key.culling {
            Culling::None => D3D11_CULL_NONE,
            Culling::Left => D3D11_CULL_BACK,
            Culling::Right => D3D11_CULL_FRONT,
        },
        DepthBias: if device.reversed_z {
            key.z_bias.saturating_neg()
        } else {
            key.z_bias
        },
        DepthClipEnable: true.into(),
        ScissorEnable: true.into(),
        // 線と、三角形の辺だけを描くときは、真にすると、幅が1.4画素の四角形になる。サンプルが1つの描画先でも同じ。
        // 線のほかでは、機能レベル10.0以下で偽にすると、サンプルごとに判定しない。
        MultisampleEnable: (topology != Topology::Lines && !key.wire_frame).into(),
        ..Default::default()
    };
    let mut state = None;
    // SAFETY: `desc`は有効で、`state`は書き込み可能である。
    unsafe { device.device.CreateRasterizerState(&desc, Some(&mut state)) }
        .os("CreateRasterizerState")?;
    Ok(required(state, "CreateRasterizerState")?)
}

fn create_depth_state(
    device: &Device,
    key: DepthKey,
) -> Result<ID3D11DepthStencilState, GraphicsError> {
    let desc = D3D11_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: if key.write {
            D3D11_DEPTH_WRITE_MASK_ALL
        } else {
            D3D11_DEPTH_WRITE_MASK_ZERO
        },
        DepthFunc: comparison(if device.reversed_z {
            key.cmp_type.reversed()
        } else {
            key.cmp_type
        }),
        ..Default::default()
    };
    let mut state = None;
    // SAFETY: `desc`は有効で、`state`は書き込み可能である。
    unsafe {
        device
            .device
            .CreateDepthStencilState(&desc, Some(&mut state))
    }
    .os("CreateDepthStencilState")?;
    Ok(required(state, "CreateDepthStencilState")?)
}

fn comparison(cmp_type: CmpType) -> D3D11_COMPARISON_FUNC {
    match cmp_type {
        CmpType::Never => D3D11_COMPARISON_NEVER,
        CmpType::Less => D3D11_COMPARISON_LESS,
        CmpType::Equal => D3D11_COMPARISON_EQUAL,
        CmpType::LessEqual => D3D11_COMPARISON_LESS_EQUAL,
        CmpType::Greater => D3D11_COMPARISON_GREATER,
        CmpType::NotEqual => D3D11_COMPARISON_NOT_EQUAL,
        CmpType::GreaterEqual => D3D11_COMPARISON_GREATER_EQUAL,
        CmpType::Always => D3D11_COMPARISON_ALWAYS,
    }
}

fn create_sampler(device: &Device, key: SamplerKey) -> Result<ID3D11SamplerState, GraphicsError> {
    let [address_u, address_v] = key.address.map(|address| match address {
        TextureAddressMode::Wrap => D3D11_TEXTURE_ADDRESS_WRAP,
        TextureAddressMode::Mirror => D3D11_TEXTURE_ADDRESS_MIRROR,
        TextureAddressMode::Clamp => D3D11_TEXTURE_ADDRESS_CLAMP,
        TextureAddressMode::Border => D3D11_TEXTURE_ADDRESS_BORDER,
    });
    let max_anisotropy = u32::from(key.max_anisotropy);
    let desc = D3D11_SAMPLER_DESC {
        Filter: match key.draw_mode {
            DrawMode::Nearest => D3D11_FILTER_MIN_MAG_MIP_POINT,
            DrawMode::Bilinear => D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            DrawMode::Anisotropic => D3D11_FILTER_ANISOTROPIC,
        },
        AddressU: address_u,
        AddressV: address_v,
        // 奥行きのある画像は使わない。
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        // 機能レベル9.1の上限は2である。
        MaxAnisotropy: match device.feature_level {
            FeatureLevel::Level9_1 => max_anisotropy.min(2),
            _ => max_anisotropy,
        },
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        // 機能レベル9.1から9.3では`MaxLOD`を変えられないので、番号に下限の値を足して、0以下にする。
        MipLODBias: if key.largest_mip_map {
            D3D11_MIP_LOD_BIAS_MIN
        } else {
            0.0
        },
        MaxLOD: D3D11_FLOAT32_MAX,
        ..Default::default()
    };
    let mut sampler = None;
    // SAFETY: `desc`は有効で、`sampler`は書き込み可能である。
    unsafe { device.device.CreateSamplerState(&desc, Some(&mut sampler)) }
        .os("CreateSamplerState")?;
    Ok(required(sampler, "CreateSamplerState")?)
}
