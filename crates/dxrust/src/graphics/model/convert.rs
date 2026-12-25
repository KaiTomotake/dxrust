//! モデルのデータの値と、描画の設定の値の対応。

use dxrust_model::{AddressMode, CompareFunction, DrawBlendMode, FilterMode, MeshCulling};

use super::super::{
    BlendMode,
    depth_fog::{Culling, TextureAddressMode},
    state::{CmpType, DrawMode},
};

/// 材質の合成方法に当たる描画の方法。
pub(crate) fn blend_mode(mode: DrawBlendMode) -> BlendMode {
    match mode {
        DrawBlendMode::NoBlend => BlendMode::NoBlend,
        // 原典のDirect3D 11の描画にない方法と、材質に計算の内容を記録できない方法は、既定の方法にする。
        DrawBlendMode::Alpha | DrawBlendMode::Xor | DrawBlendMode::Custom => BlendMode::Alpha,
        DrawBlendMode::Add => BlendMode::Add,
        DrawBlendMode::Sub | DrawBlendMode::Sub1 | DrawBlendMode::Sub2 => BlendMode::Sub,
        DrawBlendMode::Mul => BlendMode::Mul,
        DrawBlendMode::DestColor => BlendMode::DestColor,
        DrawBlendMode::InvDestColor => BlendMode::InvDestColor,
        DrawBlendMode::InvSrc => BlendMode::InvSrc,
        DrawBlendMode::MulAlpha => BlendMode::MulAlpha,
        DrawBlendMode::AlphaX4 => BlendMode::AlphaX4,
        DrawBlendMode::AddX4 => BlendMode::AddX4,
        DrawBlendMode::SrcColor => BlendMode::SrcColor,
        DrawBlendMode::HalfAdd => BlendMode::HalfAdd,
        DrawBlendMode::PmaAlpha => BlendMode::PmaAlpha,
        DrawBlendMode::PmaAdd => BlendMode::PmaAdd,
        DrawBlendMode::PmaSub => BlendMode::PmaSub,
        DrawBlendMode::PmaInvSrc => BlendMode::PmaInvSrc,
        DrawBlendMode::PmaAlphaX4 => BlendMode::PmaAlphaX4,
        DrawBlendMode::PmaAddX4 => BlendMode::PmaAddX4,
        DrawBlendMode::SpineNormal => BlendMode::SpineNormal,
        DrawBlendMode::SpineAdditive => BlendMode::SpineAdditive,
        DrawBlendMode::SpineMultiply => BlendMode::SpineMultiply,
        DrawBlendMode::SpineScreen => BlendMode::SpineScreen,
        DrawBlendMode::DstRgbSrcA => BlendMode::DstRgbSrcA,
        DrawBlendMode::InvDestColorA => BlendMode::InvDestColorA,
        DrawBlendMode::MulA => BlendMode::MulA,
        DrawBlendMode::PmaInvDestColorA => BlendMode::PmaInvDestColorA,
        DrawBlendMode::PmaMulA => BlendMode::PmaMulA,
    }
}

/// 材質に記録する合成方法。計算の内容を記録できない`Custom`では、`None`を返す。
pub(crate) fn to_draw_blend_mode(mode: BlendMode) -> Option<DrawBlendMode> {
    Some(match mode {
        BlendMode::NoBlend => DrawBlendMode::NoBlend,
        BlendMode::Alpha => DrawBlendMode::Alpha,
        BlendMode::Add => DrawBlendMode::Add,
        BlendMode::Sub => DrawBlendMode::Sub,
        BlendMode::Mul => DrawBlendMode::Mul,
        BlendMode::DestColor => DrawBlendMode::DestColor,
        BlendMode::InvDestColor => DrawBlendMode::InvDestColor,
        BlendMode::InvSrc => DrawBlendMode::InvSrc,
        BlendMode::MulAlpha => DrawBlendMode::MulAlpha,
        BlendMode::AlphaX4 => DrawBlendMode::AlphaX4,
        BlendMode::AddX4 => DrawBlendMode::AddX4,
        BlendMode::SrcColor => DrawBlendMode::SrcColor,
        BlendMode::HalfAdd => DrawBlendMode::HalfAdd,
        BlendMode::PmaAlpha => DrawBlendMode::PmaAlpha,
        BlendMode::PmaAdd => DrawBlendMode::PmaAdd,
        BlendMode::PmaSub => DrawBlendMode::PmaSub,
        BlendMode::PmaInvSrc => DrawBlendMode::PmaInvSrc,
        BlendMode::PmaAlphaX4 => DrawBlendMode::PmaAlphaX4,
        BlendMode::PmaAddX4 => DrawBlendMode::PmaAddX4,
        BlendMode::SpineNormal => DrawBlendMode::SpineNormal,
        BlendMode::SpineAdditive => DrawBlendMode::SpineAdditive,
        BlendMode::SpineMultiply => DrawBlendMode::SpineMultiply,
        BlendMode::SpineScreen => DrawBlendMode::SpineScreen,
        BlendMode::DstRgbSrcA => DrawBlendMode::DstRgbSrcA,
        BlendMode::InvDestColorA => DrawBlendMode::InvDestColorA,
        BlendMode::MulA => DrawBlendMode::MulA,
        BlendMode::PmaInvDestColorA => DrawBlendMode::PmaInvDestColorA,
        BlendMode::PmaMulA => DrawBlendMode::PmaMulA,
        BlendMode::Custom(_) => return None,
    })
}

pub(crate) fn cmp_type(function: CompareFunction) -> CmpType {
    match function {
        CompareFunction::Never => CmpType::Never,
        CompareFunction::Less => CmpType::Less,
        CompareFunction::Equal => CmpType::Equal,
        CompareFunction::LessEqual => CmpType::LessEqual,
        CompareFunction::Greater => CmpType::Greater,
        CompareFunction::NotEqual => CmpType::NotEqual,
        CompareFunction::GreaterEqual => CmpType::GreaterEqual,
        CompareFunction::Always => CmpType::Always,
    }
}

pub(crate) fn to_compare_function(cmp_type: CmpType) -> CompareFunction {
    match cmp_type {
        CmpType::Never => CompareFunction::Never,
        CmpType::Less => CompareFunction::Less,
        CmpType::Equal => CompareFunction::Equal,
        CmpType::LessEqual => CompareFunction::LessEqual,
        CmpType::Greater => CompareFunction::Greater,
        CmpType::NotEqual => CompareFunction::NotEqual,
        CmpType::GreaterEqual => CompareFunction::GreaterEqual,
        CmpType::Always => CompareFunction::Always,
    }
}

pub(crate) fn to_texture_address_mode(mode: AddressMode) -> TextureAddressMode {
    match mode {
        AddressMode::Wrap => TextureAddressMode::Wrap,
        AddressMode::Mirror => TextureAddressMode::Mirror,
        AddressMode::Clamp => TextureAddressMode::Clamp,
        AddressMode::Border => TextureAddressMode::Border,
    }
}

pub(crate) fn to_address_mode(mode: TextureAddressMode) -> AddressMode {
    match mode {
        TextureAddressMode::Wrap => AddressMode::Wrap,
        TextureAddressMode::Mirror => AddressMode::Mirror,
        TextureAddressMode::Clamp => AddressMode::Clamp,
        TextureAddressMode::Border => AddressMode::Border,
    }
}

pub(crate) fn filter_draw_mode(mode: FilterMode) -> DrawMode {
    match mode {
        FilterMode::Nearest => DrawMode::Nearest,
        FilterMode::Bilinear | FilterMode::Other => DrawMode::Bilinear,
        FilterMode::Anisotropic => DrawMode::Anisotropic,
    }
}

pub(crate) fn to_filter_mode(mode: DrawMode) -> FilterMode {
    match mode {
        DrawMode::Nearest => FilterMode::Nearest,
        DrawMode::Bilinear => FilterMode::Bilinear,
        DrawMode::Anisotropic => FilterMode::Anisotropic,
    }
}

pub(crate) fn culling(culling: MeshCulling) -> Culling {
    match culling {
        MeshCulling::None => Culling::None,
        MeshCulling::Left => Culling::Left,
        MeshCulling::Right => Culling::Right,
    }
}

pub(crate) fn to_mesh_culling(culling: Culling) -> MeshCulling {
    match culling {
        Culling::None => MeshCulling::None,
        Culling::Left => MeshCulling::Left,
        Culling::Right => MeshCulling::Right,
    }
}
