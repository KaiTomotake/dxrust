//! 描画の設定。

use dxrust_core::{ColorF, ColorU8};

use super::{
    batch::Topology,
    blend::{Blend, BlendDesc, BlendMode, BlendOp, CustomBlend, ShaderBlend},
    depth_fog::{
        DepthFogSetting,
        DepthKey,
        RasterizerKey,
        State3d,
        TextureAddressMode,
        WriteZMode,
    },
    transform::{IDENTITY_2D, Matrix2d},
};
use crate::{Dx, Error, Rect};

/// 画像を拡大、縮小するときの、画素の選び方です。DxLibの`DX_DRAWMODE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum DrawMode {
    /// 最も近い画素を使います。
    #[default]
    #[doc(alias = "DX_DRAWMODE_NEAREST")]
    Nearest,
    /// 周りの画素から線形に補間します。
    #[doc(alias = "DX_DRAWMODE_BILINEAR")]
    Bilinear,
    /// 傾きに応じて、多くの画素から補間します。品質は[`Dx::set_max_anisotropy`]で変えます。
    /// 文字列の描画では、[`DrawMode::Bilinear`]と同じです。
    #[doc(alias = "DX_DRAWMODE_ANISOTROPIC")]
    Anisotropic,
}

/// アルファテストとZバッファでの、値の比べ方です。DxLibの`DX_CMP_…`に当たります。
///
/// [`Dx::set_draw_alpha_test`]では描く画素のアルファを、指定した基準の値と比べます。
/// [`Dx::set_z_buffer_cmp_type`]では描く画素のZ値を、基準となるZバッファの値と比べます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CmpType {
    /// 描きません。
    #[doc(alias = "DX_CMP_NEVER")]
    Never,
    /// 基準より小さければ描きます。
    #[doc(alias = "DX_CMP_LESS")]
    Less,
    /// 基準と等しければ描きます。
    #[doc(alias = "DX_CMP_EQUAL")]
    Equal,
    /// 基準以下なら描きます。
    #[doc(alias = "DX_CMP_LESSEQUAL")]
    LessEqual,
    /// 基準より大きければ描きます。
    #[doc(alias = "DX_CMP_GREATER")]
    Greater,
    /// 基準と違えば描きます。
    #[doc(alias = "DX_CMP_NOTEQUAL")]
    NotEqual,
    /// 基準以上なら描きます。
    #[doc(alias = "DX_CMP_GREATEREQUAL")]
    GreaterEqual,
    /// 必ず描きます。
    #[doc(alias = "DX_CMP_ALWAYS")]
    Always,
}

impl CmpType {
    /// アルファが、基準より小さい、等しい、大きいときに描くか。
    pub(super) fn passes(self) -> [bool; 3] {
        match self {
            Self::Never => [false, false, false],
            Self::Less => [true, false, false],
            Self::Equal => [false, true, false],
            Self::LessEqual => [true, true, false],
            Self::Greater => [false, false, true],
            Self::NotEqual => [true, false, true],
            Self::GreaterEqual => [false, true, true],
            Self::Always => [true, true, true],
        }
    }

    /// 大小の向きを逆にした値に使うと、同じ結果になる比べ方。
    pub(super) fn reversed(self) -> Self {
        match self {
            Self::Less => Self::Greater,
            Self::LessEqual => Self::GreaterEqual,
            Self::Greater => Self::Less,
            Self::GreaterEqual => Self::LessEqual,
            Self::Never | Self::Equal | Self::NotEqual | Self::Always => self,
        }
    }
}

/// 画像の透過の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Transparency {
    /// アルファは、透過色の画素を消すためだけに使う。原典の`AlphaTestFlag`に当たる。
    AlphaTest,
    /// アルファを不透明度として使う。原典の`AlphaChFlag`に当たる。
    AlphaChannel,
}

/// 描画の設定。原典の`GSYS.DrawSetting`に当たる。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DrawSetting {
    draw_mode: DrawMode,
    max_anisotropy: u8,
    blend_mode: BlendMode,
    blend_param: u8,
    alpha_test: Option<(CmpType, u8)>,
    bright: [u8; 3],
    add_color: [i32; 3],
    write_alpha_channel: bool,
    ignore_graph_color: bool,
    /// `NoBlend`でも、`blend_param`を使うか。
    use_no_blend_mode_param: bool,
    /// 平行四辺形でない四角形に画像を貼るときに、細かく分けずに描くか。
    pub(super) use_old_draw_modi_graph_code: bool,
    /// 設定された描く範囲。描画先からはみ出すことがある。描画先の全体なら`None`。
    pub(super) area: Option<Rect>,
    /// 描画先を替えたときに、描く範囲を戻すか。
    pub(super) reset_on_set_draw_screen: bool,
    pub(super) transform_2d: Matrix2d,
    pub(super) depth_fog: DepthFogSetting,
}

impl Default for DrawSetting {
    fn default() -> Self {
        Self {
            draw_mode: DrawMode::default(),
            max_anisotropy: 1,
            blend_mode: BlendMode::default(),
            blend_param: 0,
            alpha_test: None,
            bright: [255; 3],
            add_color: [0; 3],
            write_alpha_channel: true,
            ignore_graph_color: false,
            use_no_blend_mode_param: false,
            use_old_draw_modi_graph_code: false,
            area: None,
            reset_on_set_draw_screen: true,
            transform_2d: IDENTITY_2D,
            depth_fog: DepthFogSetting::default(),
        }
    }
}

/// 同時に描けるかを決める、描画の状態。シェーダーとデバイスの設定がすべて決まる。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DrawState {
    pub(super) topology: Topology,
    pub(super) sampler: SamplerKey,
    pub(super) blend: BlendKey,
    pub(super) shader: ShaderBlend,
    pub(super) ignore_graph_color: bool,
    pub(super) ignore_graph_alpha: bool,
    /// アルファが基準より小さい、等しい、大きいときに描くかと、基準の値。
    pub(super) alpha_test: ([bool; 3], u8),
    pub(super) add_color: [i32; 3],
    /// 設定された描く範囲。[`DrawState::area_in`]で、描画先の内側だけにする。
    area: Option<Rect>,
    /// `None`なら、Zバッファを使わない。
    pub(super) depth: Option<DepthKey>,
    pub(super) rasterizer: RasterizerKey,
    /// 2D描画のZ値。頂点に書き込むため、違っていても同時に描ける。`None`なら、頂点が持つ値を使う。
    pub(super) z: Option<f32>,
    pub(super) transform_2d: Matrix2d,
    /// 2D描画では`None`。
    pub(super) three_d: Option<State3d>,
}

impl DrawState {
    /// 画像の色とアルファを、そのまま書き込む状態。
    pub(super) fn copy() -> Self {
        let preset = BlendMode::NoBlend.preset();
        Self {
            topology: Topology::Triangles,
            sampler: SamplerKey {
                draw_mode: DrawMode::Nearest,
                max_anisotropy: 1,
                address: [TextureAddressMode::Clamp; 2],
                largest_mip_map: false,
            },
            blend: BlendKey {
                blend: preset.blend,
                write_alpha: true,
            },
            shader: preset.shader,
            ignore_graph_color: false,
            ignore_graph_alpha: false,
            alpha_test: (CmpType::Always.passes(), 0),
            add_color: [0; 3],
            area: None,
            depth: None,
            rasterizer: RasterizerKey::default(),
            z: Some(0.0),
            transform_2d: IDENTITY_2D,
            three_d: None,
        }
    }

    /// `size`の描画先のうち、描く範囲。空なら、何も描かない。
    pub(super) fn area_in(&self, size: (u32, u32)) -> Rect {
        area_in(self.area, size)
    }
}

/// `area`のうち、`size`の描画先の内側にある部分。`None`なら全体。
fn area_in(area: Option<Rect>, (width, height): (u32, u32)) -> Rect {
    let (width, height) = (width as i32, height as i32);
    area.map_or(Rect::new(0, 0, width, height), |area| {
        Rect::new(
            area.left.clamp(0, width),
            area.top.clamp(0, height),
            area.right.clamp(0, width),
            area.bottom.clamp(0, height),
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct SamplerKey {
    pub(super) draw_mode: DrawMode,
    /// [`DrawMode::Anisotropic`]でなければ1。
    pub(super) max_anisotropy: u8,
    /// U方向とV方向の設定。
    pub(super) address: [TextureAddressMode; 2],
    /// 縮小しても、最も大きいミップマップだけを読むか。
    pub(super) largest_mip_map: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct BlendKey {
    pub(super) blend: CustomBlend,
    pub(super) write_alpha: bool,
}

impl DrawSetting {
    /// 描く範囲のほかを、既定値に戻す。
    pub(crate) fn only_area(self) -> Self {
        Self {
            area: self.area,
            ..Self::default()
        }
    }

    /// 描く範囲を、描画先の全体に戻す。
    pub(super) fn reset_area(&mut self) {
        self.area = None;
    }

    /// `size`の描画先のうち、描く範囲。
    pub(super) fn area_in(&self, size: (u32, u32)) -> Rect {
        area_in(self.area, size)
    }

    /// 混ぜない設定なら、アルファブレンドにする。不透明度は変えない。
    pub(super) fn with_alpha_blend(mut self) -> Self {
        if self.blend_mode == BlendMode::NoBlend {
            self.blend_param = self.diffuse_color().a;
            self.blend_mode = BlendMode::Alpha;
        }
        self
    }

    /// `to_z_buffer`が変える色とアルファの設定を、`other`のものにする。
    pub(super) fn restore_blend(&mut self, other: &Self) {
        self.blend_mode = other.blend_mode;
        self.blend_param = other.blend_param;
        self.alpha_test = other.alpha_test;
    }

    /// 設定されたアルファテストの、比べ方と基準の値。設定されていなければ`None`。
    pub(super) fn alpha_test(&self) -> Option<(CmpType, u8)> {
        self.alpha_test
    }

    /// 頂点の色。原典の`GetDiffuseColor`に当たる。
    pub(crate) fn diffuse_color(&self) -> ColorU8 {
        let [r, g, b] = self.bright;
        let a = match self.blend_mode {
            BlendMode::NoBlend if !self.use_no_blend_mode_param => 255,
            _ => self.blend_param,
        };
        ColorU8::new(r, g, b, a)
    }

    /// 画像を描くときの状態。
    ///
    /// `transparency`は、透過を有効にして描く画像の種類。透過を無効にして描くなら`None`にする。
    /// `integer`は、座標が整数か。原典は、小数の座標では、線形補間した縁をアルファブレンドする。
    ///
    /// 原典の`Graphics_D3D11_DrawPreparation`と`Graphics_D3D11_DeviceState_NormalDrawSetup`に当たる。
    pub(crate) fn graph_state(
        &self,
        transparency: Option<Transparency>,
        integer: bool,
    ) -> DrawState {
        // 描画先と混ぜる設定と、補間した縁では、透過色だけの画像のアルファも不透明度として使う。
        let use_alpha_channel =
            !matches!(self.blend_mode, BlendMode::NoBlend | BlendMode::DestColor)
                || (!integer && self.draw_mode == DrawMode::Bilinear);
        let transparency = transparency.map(|transparency| {
            if use_alpha_channel {
                Transparency::AlphaChannel
            } else {
                transparency
            }
        });
        let blend_mode = match (self.blend_mode, transparency) {
            (BlendMode::NoBlend, Some(Transparency::AlphaChannel)) => BlendMode::Alpha,
            (blend_mode, _) => blend_mode,
        };
        let preset = blend_mode.preset();
        let (cmp_type, alpha_ref) = match (self.alpha_test, transparency) {
            (Some(alpha_test), _) => alpha_test,
            (None, Some(Transparency::AlphaTest)) => (CmpType::Greater, 16),
            (None, _) if preset.skip_zero_alpha => (CmpType::Greater, 0),
            (None, _) => (CmpType::Always, 0),
        };
        DrawState {
            topology: Topology::Triangles,
            sampler: SamplerKey {
                draw_mode: self.draw_mode,
                max_anisotropy: match self.draw_mode {
                    DrawMode::Anisotropic => self.max_anisotropy,
                    _ => 1,
                },
                address: [TextureAddressMode::Clamp; 2],
                largest_mip_map: false,
            },
            blend: BlendKey {
                blend: preset.blend,
                write_alpha: self.write_alpha_channel,
            },
            shader: preset.shader,
            ignore_graph_color: self.ignore_graph_color,
            ignore_graph_alpha: transparency.is_none(),
            alpha_test: (cmp_type.passes(), alpha_ref),
            add_color: self.add_color,
            area: self.area,
            depth: self.depth_fog.z_2d.depth(),
            rasterizer: RasterizerKey {
                z_bias: self.depth_fog.z_2d.bias(),
                ..Default::default()
            },
            z: Some(self.depth_fog.draw_z),
            transform_2d: self.transform_2d,
            three_d: None,
        }
    }

    /// 利用者が指定した頂点の色に、輝度と不透明度を掛けた色。
    pub(super) fn vertex_color(&self, color: ColorU8) -> ColorU8 {
        let multiply = |a: u8, b: u8| (u16::from(a) * u16::from(b) / 255) as u8;
        let diffuse = self.diffuse_color();
        ColorU8::new(
            multiply(color.r, diffuse.r),
            multiply(color.g, diffuse.g),
            multiply(color.b, diffuse.b),
            multiply(color.a, diffuse.a),
        )
    }

    /// 単色の図形の頂点の色。輝度を掛け、不透明度に`color`のアルファを掛ける。
    ///
    /// 色を反転するブレンドモードでは、反転しておく。原典の`SETUP32BITCOLOR`に当たる。
    pub(crate) fn shape_color(&self, color: ColorU8) -> ColorU8 {
        let color = self.vertex_color(color);
        if self.blend_mode.preset().shader.inverse {
            ColorU8::new(255 - color.r, 255 - color.g, 255 - color.b, color.a)
        } else {
            color
        }
    }

    /// 頂点の色に掛ける値と、その後に足す値。頂点バッファの描画で使う。
    ///
    /// `shape`なら[`DrawSetting::shape_color`]、それ以外では[`DrawSetting::vertex_color`]と同じ色になる。ただし、
    /// 途中で8ビットに丸めない。
    pub(super) fn vertex_color_factors(&self, shape: bool) -> ([f32; 4], [f32; 4]) {
        let [r, g, b] = self.bright();
        let a = f32::from(self.diffuse_color().a) / 255.0;
        if shape && self.blend_mode.preset().shader.inverse {
            ([-r, -g, -b, a], [1.0, 1.0, 1.0, 0.0])
        } else {
            ([r, g, b, a], [0.0; 4])
        }
    }

    /// 描画する色に掛ける輝度。1.0で元の明るさになる。
    pub(super) fn bright(&self) -> [f32; 3] {
        self.bright.map(|value| f32::from(value) / 255.0)
    }

    /// [`DrawSetting::vertex_color`]と同じ処理をした、マテリアルの色。1を超える値も残す。
    ///
    /// `shape`なら、[`DrawSetting::shape_color`]と同じ処理をする。
    pub(super) fn material_color(&self, color: ColorF, shape: bool) -> [f32; 4] {
        let [red, green, blue] = self.bright();
        let alpha = f32::from(self.diffuse_color().a) / 255.0;
        let rgb = [color.r * red, color.g * green, color.b * blue];
        let [r, g, b] = if shape && self.blend_mode.preset().shader.inverse {
            rgb.map(|value| (1.0 - value).max(0.0))
        } else {
            rgb
        };
        [r, g, b, color.a * alpha]
    }

    /// 縁を滑らかにしない、単色の図形を描くときの状態。画像の白い部分を使う。
    pub(super) fn solid_state(&self, topology: Topology) -> DrawState {
        let state = self.graph_state(None, true);
        DrawState {
            topology,
            ..without_graph_color(state)
        }
    }

    /// 2D描画の変換行列を使うか。
    pub(crate) fn is_transformed_2d(&self) -> bool {
        self.transform_2d != IDENTITY_2D
    }

    /// 字形の画像に、`shape_color`の色を付けて描くときの状態。`integer`の意味は、`graph_state`と同じ。
    ///
    /// `DrawMode::Anisotropic`は、`DrawMode::Bilinear`とみなす。`premul`は、画像の色にアルファが掛けてあるか。掛けていなければ、画像の色は白とみなす。
    pub(crate) fn glyph_state(
        &self,
        transparency: Transparency,
        integer: bool,
        premul: bool,
    ) -> DrawState {
        let mut setting = *self;
        if setting.draw_mode == DrawMode::Anisotropic {
            // 異方性フィルターは、遠くの画素も読むため、隣の字形が混ざる。
            setting.draw_mode = DrawMode::Bilinear;
        }
        let state = setting.graph_state(Some(transparency), integer);
        DrawState {
            ignore_graph_color: state.ignore_graph_color || !premul,
            // 反転は、`shape_color`で済んでいる。
            shader: ShaderBlend {
                inverse: false,
                ..state.shader
            },
            ..state
        }
    }

    /// 色を変えずに、描いた画素のZ値だけを書き込む設定。描く範囲と変換行列は変えない。
    ///
    /// 透明な画素では書き込まない。原典の`DrawZBuffer_Pre`に当たる。
    pub(crate) fn to_z_buffer(self, write_z_mode: WriteZMode) -> Self {
        Self {
            blend_mode: BlendMode::DestColor,
            blend_param: 255,
            alpha_test: Some((CmpType::Greater, 0)),
            depth_fog: self.depth_fog.write_only(write_z_mode),
            ..self
        }
    }

    /// 縁を滑らかにする図形を描くための設定。アルファを使わない乗算を、使うものに替える。
    ///
    /// 原典の`AA_DRAW_BEGIN`に当たる。
    pub(super) fn smooth_setting(&self) -> Self {
        let mut setting = Self {
            draw_mode: DrawMode::Bilinear,
            ..*self
        };
        if self.blend_mode == BlendMode::Mul {
            setting.blend_mode = BlendMode::MulAlpha;
            setting.blend_param = 255;
        }
        setting
    }

    /// `smooth_setting`の設定で、`color`の図形の縁を滑らかにして描くときの、頂点の色と状態。
    ///
    /// シェーダーで掛ける倍率と足す色は、色が0から255に収まる前の、縁の不透明度を掛けた色に効く。縁の外側に色が
    /// 足されたり、縁が濃くなったりするブレンドモードでは、頂点の色で先に計算する。
    ///
    /// `opacity`は、図形の全体の不透明度に掛ける値。縁の不透明度と同じように効く。
    pub(super) fn smooth_draw(mut self, mut color: ColorU8, opacity: f64) -> (ColorU8, DrawState) {
        let shader = self.blend_mode.preset().shader;
        let moves_add_color = shader.mul || self.needs_premul_edge();
        let add_color = if moves_add_color {
            std::mem::take(&mut self.add_color)
        } else {
            [0; 3]
        };
        let mut state =
            without_graph_color(self.graph_state(Some(Transparency::AlphaChannel), false));
        if moves_add_color {
            // 乗算済みの方法では、倍率と不透明度も頂点の色に掛けておく。
            let (multiplier, alpha) = if shader.premul_alpha {
                state.shader.x4 = false;
                state.shader.premul_alpha = false;
                (
                    if shader.x4 { 4.0 } else { 1.0 },
                    f64::from(color.a) / 255.0,
                )
            } else {
                (1.0, 1.0)
            };
            let edge = if self.needs_premul_edge() {
                opacity
            } else {
                1.0
            };
            for (channel, value) in [&mut color.r, &mut color.g, &mut color.b]
                .into_iter()
                .zip(add_color)
            {
                let value = (f64::from(*channel) * multiplier + f64::from(value)) * alpha;
                *channel = (value.clamp(0.0, 255.0) * edge).round() as u8;
            }
        }
        color.a = (f64::from(color.a) * opacity).round() as u8;
        (color, state)
    }

    /// 縁を滑らかにする図形で、縁の不透明度を画像の色にも掛けておくか。
    ///
    /// 混ぜるときに、描画する色にアルファを掛けないブレンドモードでは`true`になる。
    pub(super) fn needs_premul_edge(&self) -> bool {
        let preset = match self.blend_mode {
            // 滑らかな縁は、アルファブレンドで描く。
            BlendMode::NoBlend => BlendMode::Alpha,
            blend_mode => blend_mode,
        }
        .preset();
        let BlendDesc { src, op, .. } = preset.blend.rgb;
        match op {
            // 係数を使わないので、アルファも掛からない。
            BlendOp::Max => true,
            // 色を0に近付けると、縁が図形より濃くなる。縁を滑らかにはできない。
            BlendOp::Min => false,
            _ => !preset.shader.mul && !matches!(src, Blend::SrcAlpha | Blend::SrcAlphaSat),
        }
    }
}

/// 画像の色に関わる設定を無効にする。単色の図形では、画像の色に意味がない。
pub(super) fn without_graph_color(state: DrawState) -> DrawState {
    DrawState {
        ignore_graph_color: false,
        shader: ShaderBlend {
            inverse: false,
            ..state.shader
        },
        ..state
    }
}

/// 2D描画の設定です。
///
/// 設定は、後から描くものに適用されます。描画を使わない設定でも、値を変えて取得できます。
impl Dx {
    pub(super) fn update_draw_setting(&self, update: impl FnOnce(&mut DrawSetting)) {
        let graphics = &self.enter().graphics;
        let mut setting = graphics.draw_setting.get();
        update(&mut setting);
        graphics.draw_setting.set(setting);
    }

    pub(super) fn draw_setting(&self) -> DrawSetting {
        self.enter().graphics.draw_setting.get()
    }

    /// 画像を拡大、縮小するときの、画素の選び方を設定します。`SetDrawMode`に当たります。
    ///
    /// 既定値は[`DrawMode::Nearest`]です。
    pub fn set_draw_mode(&self, draw_mode: DrawMode) {
        self.update_draw_setting(|setting| setting.draw_mode = draw_mode);
    }

    /// 画像を拡大、縮小するときの、画素の選び方を返します。`GetDrawMode`に当たります。
    pub fn draw_mode(&self) -> DrawMode {
        self.draw_setting().draw_mode
    }

    /// [`DrawMode::Anisotropic`]で補間に使う画素の量を設定します。`SetMaxAnisotropy`に当たります。
    ///
    /// 大きいほど、傾いた画像がきれいになります。1から16の範囲に収めます。既定値は1です。
    pub fn set_max_anisotropy(&self, max_anisotropy: u8) {
        self.update_draw_setting(|setting| setting.max_anisotropy = max_anisotropy.clamp(1, 16));
    }

    /// [`DrawMode::Anisotropic`]で補間に使う画素の量を返します。`GetMaxAnisotropy`に当たります。
    pub fn max_anisotropy(&self) -> u8 {
        self.draw_setting().max_anisotropy
    }

    /// 描画する色と描画先の色を混ぜる方法と、不透明度を設定します。
    /// `SetDrawBlendMode`と`SetDrawCustomBlendMode`に当たります。
    ///
    /// `param`は、[`BlendMode::NoBlend`]以外で、描画する色の不透明度になります。
    /// 既定値は[`BlendMode::NoBlend`]と0です。
    #[doc(alias = "SetDrawCustomBlendMode")]
    pub fn set_draw_blend_mode(&self, blend_mode: BlendMode, param: u8) {
        self.update_draw_setting(|setting| {
            setting.blend_mode = blend_mode;
            setting.blend_param = param;
        });
    }

    /// 色を混ぜる方法と、不透明度を返します。`GetDrawBlendMode`と`GetDrawCustomBlendMode`に当たります。
    #[doc(alias = "GetDrawCustomBlendMode")]
    pub fn draw_blend_mode(&self) -> (BlendMode, u8) {
        let setting = self.draw_setting();
        (setting.blend_mode, setting.blend_param)
    }

    /// [`BlendMode::NoBlend`]でも、[`Dx::set_draw_blend_mode`]の`param`を不透明度として使うかを設定します。
    /// `SetUseNoBlendModeParam`に当たります。
    ///
    /// 既定値は`false`で、`NoBlend`では`param`を使わず、255とみなします。
    pub fn set_use_no_blend_mode_param(&self, use_param: bool) {
        self.update_draw_setting(|setting| setting.use_no_blend_mode_param = use_param);
    }

    /// [`Dx::set_use_no_blend_mode_param`]の設定を返します。
    pub fn use_no_blend_mode_param(&self) -> bool {
        self.draw_setting().use_no_blend_mode_param
    }

    /// アルファによって画素を描くかを決める方法を、比べ方と基準の値で設定します。
    /// `SetDrawAlphaTest`に当たります。
    ///
    /// `None`(既定値)では、次のように決めます。
    ///
    /// - アルファを持たない画像を、透過を有効にし、[`BlendMode::NoBlend`]か[`BlendMode::DestColor`]で描くときは、
    ///   16より大きければ描きます。
    /// - `Alpha`、`Add`、`Sub`、`InvSrc`、`MulAlpha`、`AlphaX4`、`AddX4`と、これらに当たる`Pma…`では、
    ///   0より大きければ描きます。
    /// - ほかの場合は、必ず描きます。
    pub fn set_draw_alpha_test(&self, alpha_test: Option<(CmpType, u8)>) {
        self.update_draw_setting(|setting| setting.alpha_test = alpha_test);
    }

    /// アルファによって画素を描くかを決める方法を返します。`GetDrawAlphaTest`に当たります。
    pub fn draw_alpha_test(&self) -> Option<(CmpType, u8)> {
        self.draw_setting().alpha_test
    }

    /// 描画する色に掛ける輝度を設定します。`SetDrawBright`に当たります。
    ///
    /// 255で元の明るさ、0で黒になります。既定値はすべて255です。
    pub fn set_draw_bright(&self, red: u8, green: u8, blue: u8) {
        self.update_draw_setting(|setting| setting.bright = [red, green, blue]);
    }

    /// 描画する色に掛ける輝度を、赤、緑、青の順で返します。`GetDrawBright`に当たります。
    pub fn draw_bright(&self) -> (u8, u8, u8) {
        self.draw_setting().bright.into()
    }

    /// 描画する色に、輝度を掛けた後で足す値を設定します。`SetDrawAddColor`に当たります。
    ///
    /// 255で、最大の明るさを足します。負の値では暗くなります。既定値はすべて0です。
    pub fn set_draw_add_color(&self, red: i32, green: i32, blue: i32) {
        self.update_draw_setting(|setting| setting.add_color = [red, green, blue]);
    }

    /// 描画する色に足す値を、赤、緑、青の順で返します。`GetDrawAddColor`に当たります。
    pub fn draw_add_color(&self) -> (i32, i32, i32) {
        self.draw_setting().add_color.into()
    }

    /// 描画先のアルファを書き換えるかを設定します。`SetWriteAlphaChannelFlag`に当たります。
    ///
    /// 既定値は`true`です。
    pub fn set_write_alpha_channel_flag(&self, write: bool) {
        self.update_draw_setting(|setting| setting.write_alpha_channel = write);
    }

    /// 描画先のアルファを書き換えるかを返します。`GetWriteAlphaChannelFlag`に当たります。
    pub fn write_alpha_channel_flag(&self) -> bool {
        self.draw_setting().write_alpha_channel
    }

    /// 画像の色を白とみなすかを設定します。`SetIgnoreDrawGraphColor`に当たります。
    ///
    /// `true`にすると、画像の形だけを、輝度の色で描きます。既定値は`false`です。
    pub fn set_ignore_draw_graph_color(&self, ignore: bool) {
        self.update_draw_setting(|setting| setting.ignore_graph_color = ignore);
    }

    /// 画像の色を白とみなすかを返します。`GetIgnoreDrawGraphColor`に当たります。
    pub fn ignore_draw_graph_color(&self) -> bool {
        self.draw_setting().ignore_graph_color
    }

    /// 描く範囲を設定します。`SetDrawArea`に当たります。
    ///
    /// 範囲の外には描きません。座標の原点は変わりません。左右か上下が逆なら入れ替え、描画先からはみ出す部分は
    /// 切り捨てます。範囲が空なら、何も描かなくなります。
    ///
    /// 既定値は描画先の全体です。[`Dx::set_draw_screen`]を呼ぶと、既定値に戻ります。
    /// [`Dx::set_use_set_draw_screen_setting_reset`]で、戻さないようにもできます。
    /// 画面に描いているときは、画面の大きさを変えても既定値に戻ります。
    /// [`Dx::clear_draw_screen`]と[`Dx::clear_draw_screen_rect`]には影響しません。
    pub fn set_draw_area(&self, rect: Rect) {
        let area = Rect::new(
            rect.left.min(rect.right),
            rect.top.min(rect.bottom),
            rect.left.max(rect.right),
            rect.top.max(rect.bottom),
        );
        self.update_draw_setting(|setting| setting.area = Some(area));
    }

    /// 描く範囲を、描画先の全体に戻します。`SetDrawAreaFull`に当たります。
    pub fn set_draw_area_full(&self) {
        self.update_draw_setting(DrawSetting::reset_area);
    }

    /// 描く範囲のうち、現在の描画先の内側にある部分を返します。`GetDrawArea`に当たります。
    pub fn draw_area(&self) -> Rect {
        area_in(self.draw_setting().area, self.draw_screen_size())
    }

    /// まだ描いていないものを、描画先に描きます。`RenderVertex`に当たります。
    ///
    /// 描画の関数は、同じ設定で描くものをまとめて、後から描きます。描画の結果を使うdxrustの関数は、
    /// 必要なときにこの処理をするため、通常は呼ぶ必要はありません。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときと、描画の資源を作れないときは、[`Error::Graphics`]を返します。
    pub fn render_vertex(&self) -> Result<(), Error> {
        Ok(self.enter().graphics.get()?.render_vertex()?)
    }

    /// 最後の[`Dx::screen_flip`]と、その前の[`Dx::screen_flip`]の間に、GPUに描画を命令した回数を返します。
    /// `GetDrawCallCount`に当たります。
    ///
    /// 同じ画像を同じ設定で続けて描くと、1回にまとまります。
    pub fn draw_call_count(&self) -> u32 {
        self.enter().graphics.frame.get().draw_call_count
    }

    /// 最後の2回の[`Dx::screen_flip`]の間隔から計算した、1秒あたりのフレーム数を返します。`GetFPS`に当たります。
    ///
    /// まだ2回呼んでいなければ`None`です。
    pub fn fps(&self) -> Option<f32> {
        self.enter().graphics.frame.get().fps()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 描画先を変えない方法でも透過色だけの画像は16より大きいアルファを通す() {
        // 描画の結果からは分からないため、状態を調べる。
        let setting = DrawSetting {
            blend_mode: BlendMode::DestColor,
            ..Default::default()
        };
        let alpha_test = |transparency| setting.graph_state(transparency, true).alpha_test;
        let greater = [false, false, true];
        assert_eq!(alpha_test(Some(Transparency::AlphaTest)), (greater, 16));
        assert_eq!(alpha_test(Some(Transparency::AlphaChannel)), ([true; 3], 0));
        assert_eq!(alpha_test(None), ([true; 3], 0));
    }
}
