//! 描画する色と、描画先の色を混ぜる方法。
//!
//! 値は、原典の`g_DefaultBlendDescArray`(`DxGraphicsD3D11.cpp`)と同じ。

use windows::Win32::Graphics::Direct3D11::{
    D3D11_BLEND,
    D3D11_BLEND_DEST_ALPHA,
    D3D11_BLEND_DEST_COLOR,
    D3D11_BLEND_INV_DEST_ALPHA,
    D3D11_BLEND_INV_DEST_COLOR,
    D3D11_BLEND_INV_SRC_ALPHA,
    D3D11_BLEND_INV_SRC_COLOR,
    D3D11_BLEND_ONE,
    D3D11_BLEND_OP,
    D3D11_BLEND_OP_ADD,
    D3D11_BLEND_OP_MAX,
    D3D11_BLEND_OP_MIN,
    D3D11_BLEND_OP_REV_SUBTRACT,
    D3D11_BLEND_OP_SUBTRACT,
    D3D11_BLEND_SRC_ALPHA,
    D3D11_BLEND_SRC_ALPHA_SAT,
    D3D11_BLEND_SRC_COLOR,
    D3D11_BLEND_ZERO,
    D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_COLOR_WRITE_ENABLE_ALPHA,
    D3D11_RENDER_TARGET_BLEND_DESC,
};

/// 描画する色と描画先の色を混ぜる方法です。DxLibの`DX_BLENDMODE_…`に当たります。
///
/// 説明の中の記号は、次の値を表します。どれも0から1の範囲です。
///
/// - `S`: 描画する色。画像の色に、[`Dx::set_draw_bright`](crate::Dx::set_draw_bright)の輝度を掛けたものです。
/// - `A`: 不透明度。[`Dx::set_draw_blend_mode`](crate::Dx::set_draw_blend_mode)の`param`を255で割り、
///   画像のアルファを掛けたものです。画像のアルファは、透過を有効にして描くときだけ使います。
/// - `D`: 描画先の色
/// - `Da`: 描画先のアルファ
///
/// 特に書かなければ、アルファにも色と同じ計算をします。計算の結果は、0から1の範囲に収めます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum BlendMode {
    /// `S`で上書きします。`param`は使いません。
    ///
    /// アルファを持つ画像を、透過を有効にして描くときは、[`BlendMode::Alpha`]と同じ計算をします。
    #[default]
    #[doc(alias = "DX_BLENDMODE_NOBLEND")]
    NoBlend,
    /// アルファブレンド。`S * A + D * (1 - A)`
    #[doc(alias = "DX_BLENDMODE_ALPHA")]
    Alpha,
    /// 加算。`D + S * A`
    #[doc(alias = "DX_BLENDMODE_ADD")]
    Add,
    /// 減算。`D - S * A`
    #[doc(alias = "DX_BLENDMODE_SUB")]
    #[doc(alias = "DX_BLENDMODE_SUB1")]
    Sub,
    /// 乗算。`D * S`。色には、不透明度を使いません。
    #[doc(alias = "DX_BLENDMODE_MUL")]
    Mul,
    /// 描画先を変えません。
    #[doc(alias = "DX_BLENDMODE_DESTCOLOR")]
    DestColor,
    /// 描画先を反転した色を掛けます。`S * (1 - D)`
    #[doc(alias = "DX_BLENDMODE_INVDESTCOLOR")]
    InvDestColor,
    /// 画像の色を反転して、アルファブレンドします。輝度は、反転した後に掛けます。
    #[doc(alias = "DX_BLENDMODE_INVSRC")]
    InvSrc,
    /// 不透明度を考慮する乗算。`D * (1 - A + S * A)`
    #[doc(alias = "DX_BLENDMODE_MULA")]
    MulAlpha,
    /// `S`を4倍にして、アルファブレンドします。
    #[doc(alias = "DX_BLENDMODE_ALPHA_X4")]
    AlphaX4,
    /// `S`を4倍にして、加算します。
    #[doc(alias = "DX_BLENDMODE_ADD_X4")]
    AddX4,
    /// `S`とアルファで上書きします。
    #[doc(alias = "DX_BLENDMODE_SRCCOLOR")]
    SrcColor,
    /// 半加算。`S + D * (1 - A)`
    #[doc(alias = "DX_BLENDMODE_HALF_ADD")]
    HalfAdd,
    /// アルファが掛かった画像用の、アルファブレンド。`P + D * (1 - A)`
    ///
    /// 名前が`Pma`で始まる方法の`P`は、`S`に、`param`を255で割った値を掛けたものです。
    #[doc(alias = "DX_BLENDMODE_PMA_ALPHA")]
    PmaAlpha,
    /// アルファが掛かった画像用の、加算。`D + P`
    #[doc(alias = "DX_BLENDMODE_PMA_ADD")]
    PmaAdd,
    /// アルファが掛かった画像用の、減算。`D - P`
    #[doc(alias = "DX_BLENDMODE_PMA_SUB")]
    PmaSub,
    /// アルファが掛かった画像用の、[`BlendMode::InvSrc`]。`P + D * (1 - A)`
    #[doc(alias = "DX_BLENDMODE_PMA_INVSRC")]
    PmaInvSrc,
    /// アルファが掛かった画像用の、[`BlendMode::AlphaX4`]。`P * 4 + D * (1 - A)`
    #[doc(alias = "DX_BLENDMODE_PMA_ALPHA_X4")]
    PmaAlphaX4,
    /// アルファが掛かった画像用の、[`BlendMode::AddX4`]。`D + P * 4`
    #[doc(alias = "DX_BLENDMODE_PMA_ADD_X4")]
    PmaAddX4,
    /// SpineのNormal。`S * A + D * (1 - A)`。アルファは`A + Da * (1 - A)`です。
    #[doc(alias = "DX_BLENDMODE_SPINE_NORMAL")]
    SpineNormal,
    /// SpineのAdditive。`D + S * A`。アルファは`Da + A`です。
    #[doc(alias = "DX_BLENDMODE_SPINE_ADDITIVE")]
    SpineAdditive,
    /// SpineのMultiply。`S * D + D * (1 - A)`。アルファは`(A + Da) * (1 - A)`です。
    #[doc(alias = "DX_BLENDMODE_SPINE_MULTIPLY")]
    SpineMultiply,
    /// SpineのScreen。`S + D * (1 - S)`。アルファは`(A + Da) * (1 - A)`です。
    #[doc(alias = "DX_BLENDMODE_SPINE_SCREEN")]
    SpineScreen,
    /// 色を変えず、アルファだけを`A`で上書きします。
    #[doc(alias = "DX_BLENDMODE_DST_RGB_SRC_A")]
    DstRgbSrcA,
    /// 色を変えず、アルファを`A * (1 - Da)`にします。
    #[doc(alias = "DX_BLENDMODE_INVDESTCOLOR_A")]
    InvDestColorA,
    /// 色を変えず、アルファを`Da * A`にします。
    #[doc(alias = "DX_BLENDMODE_MUL_A")]
    MulA,
    /// アルファが掛かった画像用の、[`BlendMode::InvDestColorA`]。色は`D * A`、アルファは`A * (1 - Da)`です。
    #[doc(alias = "DX_BLENDMODE_PMA_INVDESTCOLOR_A")]
    PmaInvDestColorA,
    /// アルファが掛かった画像用の、[`BlendMode::MulA`]。色は`D * A`、アルファは`Da * A`です。
    #[doc(alias = "DX_BLENDMODE_PMA_MUL_A")]
    PmaMulA,
    /// 指定した計算。DxLibの`SetDrawCustomBlendMode`に当たります。
    #[doc(alias = "SetDrawCustomBlendMode")]
    #[doc(alias = "GetDrawCustomBlendMode")]
    #[doc(alias = "DX_BLENDMODE_CUSTOM")]
    Custom(CustomBlend),
}

/// [`BlendMode::Custom`]の、色とアルファの計算です。
///
/// 乗算済みアルファの画像の描画は、次のように書けます。
///
/// ```
/// use dxrust::{Blend, BlendDesc, BlendMode, BlendOp, CustomBlend};
///
/// let desc = BlendDesc {
///     src: Blend::One,
///     dest: Blend::InvSrcAlpha,
///     op: BlendOp::Add,
/// };
/// let mode = BlendMode::Custom(CustomBlend {
///     rgb: desc,
///     alpha: desc,
/// });
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CustomBlend {
    /// 赤、緑、青の計算。
    pub rgb: BlendDesc,
    /// アルファの計算。
    pub alpha: BlendDesc,
}

/// 描画する値に`src`を、描画先の値に`dest`を掛けて、`op`でまとめる計算です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlendDesc {
    /// 描画する値に掛けるもの。
    pub src: Blend,
    /// 描画先の値に掛けるもの。
    pub dest: Blend,
    /// 掛けた2つの値をまとめる方法。
    pub op: BlendOp,
}

impl BlendDesc {
    const fn new(src: Blend, dest: Blend, op: BlendOp) -> Self {
        Self { src, dest, op }
    }

    const fn add(src: Blend, dest: Blend) -> Self {
        Self::new(src, dest, BlendOp::Add)
    }
}

/// [`BlendDesc`]で、値に掛けるものです。DxLibの`DX_BLEND_…`に当たります。
///
/// アルファの計算では、`…Color`は、対応する`…Alpha`と同じです。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Blend {
    /// 0。
    #[doc(alias = "DX_BLEND_ZERO")]
    Zero,
    /// 1。
    #[doc(alias = "DX_BLEND_ONE")]
    One,
    /// 描画する色。
    #[doc(alias = "DX_BLEND_SRC_COLOR")]
    SrcColor,
    /// 1から、描画する色を引いた値。
    #[doc(alias = "DX_BLEND_INV_SRC_COLOR")]
    InvSrcColor,
    /// 描画するアルファ。
    #[doc(alias = "DX_BLEND_SRC_ALPHA")]
    SrcAlpha,
    /// 1から、描画するアルファを引いた値。
    #[doc(alias = "DX_BLEND_INV_SRC_ALPHA")]
    InvSrcAlpha,
    /// 描画先の色。
    #[doc(alias = "DX_BLEND_DEST_COLOR")]
    DestColor,
    /// 1から、描画先の色を引いた値。
    #[doc(alias = "DX_BLEND_INV_DEST_COLOR")]
    InvDestColor,
    /// 描画先のアルファ。
    #[doc(alias = "DX_BLEND_DEST_ALPHA")]
    DestAlpha,
    /// 1から、描画先のアルファを引いた値。
    #[doc(alias = "DX_BLEND_INV_DEST_ALPHA")]
    InvDestAlpha,
    /// 色の計算では、描画するアルファと、1から描画先のアルファを引いた値の、小さい方。アルファの計算では1。
    ///
    /// 機能レベル9.xでは使えません。描画すると`Error`になります。
    #[doc(alias = "DX_BLEND_SRC_ALPHA_SAT")]
    SrcAlphaSat,
}

impl Blend {
    fn to_d3d11(self) -> D3D11_BLEND {
        match self {
            Self::Zero => D3D11_BLEND_ZERO,
            Self::One => D3D11_BLEND_ONE,
            Self::SrcColor => D3D11_BLEND_SRC_COLOR,
            Self::InvSrcColor => D3D11_BLEND_INV_SRC_COLOR,
            Self::SrcAlpha => D3D11_BLEND_SRC_ALPHA,
            Self::InvSrcAlpha => D3D11_BLEND_INV_SRC_ALPHA,
            Self::DestColor => D3D11_BLEND_DEST_COLOR,
            Self::InvDestColor => D3D11_BLEND_INV_DEST_COLOR,
            Self::DestAlpha => D3D11_BLEND_DEST_ALPHA,
            Self::InvDestAlpha => D3D11_BLEND_INV_DEST_ALPHA,
            Self::SrcAlphaSat => D3D11_BLEND_SRC_ALPHA_SAT,
        }
    }

    /// アルファの計算で使う値。Direct3D 11は、アルファの計算に色の値を指定できない。
    fn to_d3d11_alpha(self) -> D3D11_BLEND {
        match self {
            Self::SrcColor => Self::SrcAlpha,
            Self::InvSrcColor => Self::InvSrcAlpha,
            Self::DestColor => Self::DestAlpha,
            Self::InvDestColor => Self::InvDestAlpha,
            Self::SrcAlphaSat => Self::One,
            other => other,
        }
        .to_d3d11()
    }
}

/// [`BlendDesc`]で、2つの値をまとめる方法です。DxLibの`DX_BLENDOP_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlendOp {
    /// 足します。
    #[doc(alias = "DX_BLENDOP_ADD")]
    Add,
    /// 描画する値から、描画先の値を引きます。
    #[doc(alias = "DX_BLENDOP_SUBTRACT")]
    Subtract,
    /// 描画先の値から、描画する値を引きます。
    #[doc(alias = "DX_BLENDOP_REV_SUBTRACT")]
    RevSubtract,
    /// 小さい方にします。[`BlendDesc`]の`src`と`dest`は使いません。
    #[doc(alias = "DX_BLENDOP_MIX")]
    Min,
    /// 大きい方にします。[`BlendDesc`]の`src`と`dest`は使いません。
    #[doc(alias = "DX_BLENDOP_MAX")]
    Max,
}

impl BlendOp {
    fn to_d3d11(self) -> D3D11_BLEND_OP {
        match self {
            Self::Add => D3D11_BLEND_OP_ADD,
            Self::Subtract => D3D11_BLEND_OP_SUBTRACT,
            Self::RevSubtract => D3D11_BLEND_OP_REV_SUBTRACT,
            Self::Min => D3D11_BLEND_OP_MIN,
            Self::Max => D3D11_BLEND_OP_MAX,
        }
    }
}

/// 混ぜる前に、シェーダーで行う処理。原典の`DX_D3D11_BASIC_SHADER_BLENDTYPE_…`に当たる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct ShaderBlend {
    /// 画像の色を反転する。
    pub(super) inverse: bool,
    /// 色を4倍にする。
    pub(super) x4: bool,
    /// アルファが小さいほど白に近付ける。
    pub(super) mul: bool,
    /// アルファが掛かった色として扱う。
    pub(super) premul_alpha: bool,
    /// 最後に、色にアルファを掛ける。
    pub(super) mul_alpha: bool,
}

/// [`BlendMode`]ごとの設定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BlendPreset {
    pub(super) shader: ShaderBlend,
    pub(super) blend: CustomBlend,
    /// アルファが0の画素を描かない。
    pub(super) skip_zero_alpha: bool,
}

impl BlendMode {
    pub(super) fn preset(self) -> BlendPreset {
        use Blend::*;

        const NORMAL: ShaderBlend = ShaderBlend {
            inverse: false,
            x4: false,
            mul: false,
            premul_alpha: false,
            mul_alpha: false,
        };
        const PREMUL: ShaderBlend = ShaderBlend {
            premul_alpha: true,
            ..NORMAL
        };
        let inverse = |shader| ShaderBlend {
            inverse: true,
            ..shader
        };
        let x4 = |shader| ShaderBlend { x4: true, ..shader };
        let mul = ShaderBlend {
            mul: true,
            ..NORMAL
        };

        let add = BlendDesc::add;
        let same = |desc| (desc, desc);
        let alpha_blend = same(add(SrcAlpha, InvSrcAlpha));
        let premul_alpha_blend = same(add(One, InvSrcAlpha));
        let keep = add(Zero, One);

        let (shader, (rgb, alpha), skip_zero_alpha) = match self {
            // 原典では混ぜる機能を無効にする。結果は同じになる。
            Self::NoBlend => (NORMAL, same(add(One, Zero)), false),
            Self::Alpha => (NORMAL, alpha_blend, true),
            Self::Add => (NORMAL, same(add(SrcAlpha, One)), true),
            Self::Sub => {
                let desc = BlendDesc::new(SrcAlpha, One, BlendOp::RevSubtract);
                (NORMAL, same(desc), true)
            }
            Self::Mul => (NORMAL, same(add(Zero, SrcColor)), false),
            Self::DestColor => (NORMAL, same(keep), false),
            Self::InvDestColor => (NORMAL, same(add(InvDestColor, Zero)), false),
            Self::InvSrc => (inverse(NORMAL), alpha_blend, true),
            Self::MulAlpha => (mul, same(add(Zero, SrcColor)), true),
            Self::AlphaX4 => (x4(NORMAL), alpha_blend, true),
            Self::AddX4 => (x4(NORMAL), same(add(SrcAlpha, One)), true),
            Self::SrcColor => (NORMAL, same(add(One, Zero)), false),
            Self::HalfAdd => (NORMAL, premul_alpha_blend, false),
            Self::PmaAlpha => (PREMUL, premul_alpha_blend, true),
            Self::PmaAdd => (PREMUL, same(add(One, One)), true),
            Self::PmaSub => {
                let desc = BlendDesc::new(One, One, BlendOp::RevSubtract);
                (PREMUL, same(desc), true)
            }
            Self::PmaInvSrc => (inverse(PREMUL), premul_alpha_blend, true),
            Self::PmaAlphaX4 => (x4(PREMUL), premul_alpha_blend, true),
            Self::PmaAddX4 => (x4(PREMUL), same(add(One, One)), true),
            Self::SpineNormal => {
                let rgb = add(SrcAlpha, InvSrcAlpha);
                (NORMAL, (rgb, add(One, InvSrcAlpha)), false)
            }
            Self::SpineAdditive => (NORMAL, (add(SrcAlpha, One), add(One, One)), false),
            Self::SpineMultiply => {
                let rgb = add(DestColor, InvSrcAlpha);
                (NORMAL, (rgb, add(InvSrcAlpha, InvSrcAlpha)), false)
            }
            Self::SpineScreen => {
                let rgb = add(One, InvSrcColor);
                (NORMAL, (rgb, add(InvSrcAlpha, InvSrcAlpha)), false)
            }
            Self::DstRgbSrcA => (NORMAL, (keep, add(One, Zero)), false),
            Self::InvDestColorA => (NORMAL, (keep, add(InvDestAlpha, Zero)), false),
            Self::MulA => (NORMAL, (keep, add(Zero, SrcAlpha)), false),
            Self::PmaInvDestColorA => {
                let rgb = add(Zero, SrcAlpha);
                (NORMAL, (rgb, add(InvDestAlpha, Zero)), false)
            }
            Self::PmaMulA => (NORMAL, same(add(Zero, SrcAlpha)), false),
            Self::Custom(CustomBlend { rgb, alpha }) => (NORMAL, (rgb, alpha), false),
        };
        BlendPreset {
            shader,
            blend: CustomBlend { rgb, alpha },
            skip_zero_alpha,
        }
    }
}

impl CustomBlend {
    pub(super) fn to_d3d11(self, write_alpha: bool) -> D3D11_RENDER_TARGET_BLEND_DESC {
        let mut write_mask = D3D11_COLOR_WRITE_ENABLE_ALL.0;
        if !write_alpha {
            write_mask &= !D3D11_COLOR_WRITE_ENABLE_ALPHA.0;
        }
        D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: self.rgb.src.to_d3d11(),
            DestBlend: self.rgb.dest.to_d3d11(),
            BlendOp: self.rgb.op.to_d3d11(),
            SrcBlendAlpha: self.alpha.src.to_d3d11_alpha(),
            DestBlendAlpha: self.alpha.dest.to_d3d11_alpha(),
            BlendOpAlpha: self.alpha.op.to_d3d11(),
            RenderTargetWriteMask: write_mask as u8,
        }
    }
}
