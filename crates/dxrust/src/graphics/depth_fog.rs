//! Zバッファ、カリング、テクスチャ座標、フォグの設定と、それらを使う3D描画の状態。

use dxrust_core::{
    Error as CoreError,
    math::{Float2, MatrixD, VectorD},
};

use super::{
    batch::MeshEffect,
    lighting::Surface,
    state::{CmpType, DrawSetting, DrawState},
    transform::{Transform, check_matrix},
};
use crate::{Dx, DxBuilder, Error};

/// 描かないポリゴンの向きです。DxLibの`DX_CULLING_…`に当たります。
///
/// 向きは、画面に映った三角形の頂点を、順にたどったときの回り方です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Culling {
    /// 向きによらず描きます。
    #[default]
    #[doc(alias = "DX_CULLING_NONE")]
    None,
    /// 左回り(反時計回り)の三角形を描きません。
    #[doc(alias = "DX_CULLING_LEFT")]
    Left,
    /// 右回り(時計回り)の三角形を描きません。
    #[doc(alias = "DX_CULLING_RIGHT")]
    Right,
}

/// 画像の座標が0から1の範囲の外にあるときの扱いです。DxLibの`DX_TEXADDRESS_…`に当たります。
///
/// 機能レベル10.0未満のデバイスでは、[`Clamp`](Self::Clamp)以外は、幅と高さがどちらも2の累乗の画像だけで使えます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TextureAddressMode {
    /// 画像を繰り返します。
    #[doc(alias = "DX_TEXADDRESS_WRAP")]
    Wrap,
    /// 1回ごとに反転しながら、画像を繰り返します。
    #[doc(alias = "DX_TEXADDRESS_MIRROR")]
    Mirror,
    /// 端の画素を引き伸ばします。
    #[default]
    #[doc(alias = "DX_TEXADDRESS_CLAMP")]
    Clamp,
    /// 透明な黒にします。
    #[doc(alias = "DX_TEXADDRESS_BORDER")]
    Border,
}

/// フォグの濃さの決め方です。DxLibの`DX_FOGMODE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FogMode {
    /// 指数関数で濃くします。元の色の残る割合は、`exp(-距離 * 密度)`です。
    #[doc(alias = "DX_FOGMODE_EXP")]
    Exp,
    /// 指数の2乗で濃くします。元の色の残る割合は、`exp(-(距離 * 密度)^2)`です。
    #[doc(alias = "DX_FOGMODE_EXP2")]
    Exp2,
    /// 始まりの距離から終わりの距離まで、一定の割合で濃くします。
    #[default]
    #[doc(alias = "DX_FOGMODE_LINEAR")]
    Linear,
}

/// [`Dx::draw_to_z_buffer`]と`…_to_z_buffer`の関数で、Zバッファに書き込む値の種類です。DxLibの`DX_ZWRITE_…`に当たります。
///
/// 後から[`Dx::set_use_z_buffer_flag`]を`true`にして描くものが、書き込んだ部分に描かれるかを決めます。
/// 描くもののZ値([`Dx::set_draw_z`]、既定値は0.2)と、比べ方([`Dx::set_z_buffer_cmp_type`])は、
/// 既定のままとします。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WriteZMode {
    /// 最も手前の0.0を書き込みます。書き込んだ部分には、描かれなくなります。
    #[doc(alias = "DX_ZWRITE_MASK")]
    Mask,
    /// 奥に近い0.9を書き込みます。[`WriteZMode::Mask`]で覆った部分のうち、書き込んだ部分だけに描けるようになります。
    #[doc(alias = "DX_ZWRITE_CLEAR")]
    Clear,
}

/// Zバッファの設定。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ZSetting {
    use_buffer: bool,
    write: bool,
    cmp_type: CmpType,
    bias: i32,
}

impl Default for ZSetting {
    fn default() -> Self {
        Self {
            use_buffer: false,
            write: false,
            cmp_type: CmpType::LessEqual,
            bias: 0,
        }
    }
}

/// Zバッファを使って描く方法。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct DepthKey {
    /// 手前を0、奥を1として、描くもののZ値をZバッファの値と比べる方法。
    pub(super) cmp_type: CmpType,
    pub(super) write: bool,
}

/// 図形を画素に分ける方法。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) struct RasterizerKey {
    pub(super) culling: Culling,
    /// 手前を0、奥を1とする値に足す。
    pub(super) z_bias: i32,
    /// 三角形の辺だけを描くか。
    pub(super) wire_frame: bool,
}

impl ZSetting {
    pub(super) fn depth(&self) -> Option<DepthKey> {
        self.use_buffer.then_some(DepthKey {
            cmp_type: self.cmp_type,
            write: self.write,
        })
    }

    /// Zバッファを使わないときは、結果に影響しないため0にする。
    pub(super) fn bias(&self) -> i32 {
        if self.use_buffer { self.bias } else { 0 }
    }
}

/// フォグの設定。
#[derive(Debug, Clone, Copy, PartialEq)]
struct FogSetting {
    enable: bool,
    mode: FogMode,
    color: [u8; 3],
    start: f32,
    end: f32,
    /// 垂直フォグの密度の基準になる高さ。通常のフォグでは使わない。
    density_start: f32,
    density: f32,
}

/// シェーダーに渡す、フォグの計算の方法。
///
/// 元の色の残る割合は、`(base - 距離) * scale`から、`mode`の方法で求める。指数関数では、この値の符号を反転したものが指数になる。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct FogParam {
    pub(super) color: [u8; 3],
    pub(super) mode: FogMode,
    pub(super) base: f32,
    pub(super) scale: f32,
}

impl FogParam {
    /// どの距離でも、元の色を変えない。
    pub(super) const NONE: Self = Self {
        color: [0; 3],
        mode: FogMode::Exp,
        base: 0.0,
        scale: 0.0,
    };
}

impl FogSetting {
    /// `density`は、指数関数での`base`と`scale`。
    fn param(&self, density: (f32, f32)) -> FogParam {
        if !self.enable {
            return FogParam::NONE;
        }
        let (base, scale) = match self.mode {
            FogMode::Exp | FogMode::Exp2 => density,
            FogMode::Linear => (self.end, linear_scale(self.start, self.end)),
        };
        FogParam {
            color: self.color,
            mode: self.mode,
            base,
            scale,
        }
    }

    fn set_start_end(&mut self, start: f32, end: f32) -> Result<(), CoreError> {
        check_finite("start", start)?;
        check_finite("end", end)?;
        // GPUは、正規化数でない値を0とみなす。
        if !linear_scale(start, end).is_normal() {
            return Err(CoreError::invalid_argument(
                "end",
                "`start`との差を、0や極端な大きさにしないでください",
            ));
        }
        (self.start, self.end) = (start, end);
        Ok(())
    }
}

/// `start`から`end`までの長さの逆数。
fn linear_scale(start: f32, end: f32) -> f32 {
    (1.0 / (f64::from(end) - f64::from(start))) as f32
}

fn check_finite(name: &'static str, value: f32) -> Result<(), CoreError> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(CoreError::invalid_argument(name, "有限の値にしてください"))
    }
}

/// 1つのシェーダーで同時に使える画像の数。原典の`USE_TEXTURESTAGE_NUM`に当たる。
pub(super) const STAGE_NUM: usize = 16;

/// 画像の座標UとVを求める係数。U、V、1に順に掛けて足す。
pub(crate) type TextureTransform = [[f32; 3]; 2];

/// 3D描画に関わる設定。Zバッファとカリングの設定は、2D描画でも使う。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct DepthFogSetting {
    pub(super) z_2d: ZSetting,
    z_3d: ZSetting,
    /// 2D描画のZ値。
    pub(super) draw_z: f32,
    culling: Culling,
    /// 画像の番号ごとの、U方向とV方向の設定。
    pub(super) texture_address: [[TextureAddressMode; 2]; STAGE_NUM],
    pub(super) texture_transform: TextureTransform,
    fog: FogSetting,
    vertical_fog: FogSetting,
}

/// 原典の`DX_D3D11_VS_CONST_FOG`に当たる、フォグの値。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ShaderFog {
    /// 使わないなら`None`。
    pub(super) mode: Option<FogMode>,
    pub(super) color: [f32; 3],
    /// 元の色が残る割合は、`linear_add + 距離 * linear_div`。
    pub(super) linear_add: f32,
    pub(super) linear_div: f32,
    pub(super) density: f32,
    pub(super) density_start: f32,
}

impl FogSetting {
    fn shader_fog(&self) -> ShaderFog {
        let scale = 1.0 / (f64::from(self.end) - f64::from(self.start));
        ShaderFog {
            mode: self.enable.then_some(self.mode),
            color: self.color.map(|value| f32::from(value) / 255.0),
            linear_add: (f64::from(self.end) * scale) as f32,
            linear_div: -scale as f32,
            density: self.density,
            density_start: self.density_start,
        }
    }
}

impl DepthFogSetting {
    /// 利用者のシェーダーに渡す、`fog`と`vertical_fog`の値。
    pub(super) fn shader_fogs(&self) -> [ShaderFog; 2] {
        [self.fog, self.vertical_fog].map(|fog| fog.shader_fog())
    }

    /// 3D描画で、ワールド座標のY座標を使うか。
    pub(super) fn uses_height(&self) -> bool {
        self.vertical_fog.enable
    }
}

impl Default for DepthFogSetting {
    fn default() -> Self {
        let fog = FogSetting {
            enable: false,
            mode: FogMode::default(),
            color: [255; 3],
            start: 0.0,
            end: 1500.0,
            density_start: 0.0,
            density: 1.0,
        };
        Self {
            z_2d: ZSetting::default(),
            z_3d: ZSetting::default(),
            draw_z: 0.2,
            culling: Culling::default(),
            texture_address: [[TextureAddressMode::default(); 2]; STAGE_NUM],
            texture_transform: IDENTITY_TEXTURE_TRANSFORM,
            fog,
            vertical_fog: FogSetting { end: 1.0, ..fog },
        }
    }
}

impl DepthFogSetting {
    /// 2D描画で、Zバッファの内容によらずに、`mode`の値を書き込む設定にする。
    pub(super) fn write_only(self, mode: WriteZMode) -> Self {
        Self {
            z_2d: ZSetting {
                use_buffer: true,
                write: true,
                cmp_type: CmpType::Always,
                bias: 0,
            },
            // 奥の値は原典と同じ。`clear_draw_screen`の値(1.0)より手前にする。
            draw_z: match mode {
                WriteZMode::Mask => 0.0,
                WriteZMode::Clear => 0.9,
            },
            ..self
        }
    }
}

/// 画像の座標を変えない`TextureTransform`。
pub(crate) const IDENTITY_TEXTURE_TRANSFORM: TextureTransform = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

/// [`Dx::set_texture_address_transform`]の引数から、画像の座標の係数を求める。
pub(crate) fn texture_transform(
    translation: Float2,
    scale: Float2,
    rotation_center: Float2,
    rotation: f32,
) -> Result<TextureTransform, CoreError> {
    for (name, values) in [
        ("translation", [translation.u, translation.v]),
        ("scale", [scale.u, scale.v]),
        ("rotation_center", [rotation_center.u, rotation_center.v]),
        ("rotation", [rotation, rotation]),
    ] {
        for value in values {
            check_finite(name, value)?;
        }
    }
    let vector = |value: Float2, z| VectorD::new(f64::from(value.u), f64::from(value.v), z);
    let center = vector(rotation_center, 0.0);
    matrix_texture_transform(
        &(MatrixD::translation(center * -1.0)
            * MatrixD::rotation_z(f64::from(rotation))
            * MatrixD::translation(center)
            * MatrixD::translation(vector(translation, 0.0))
            * MatrixD::scaling(vector(scale, 1.0))),
    )
}

/// [`Dx::set_texture_address_transform_matrix`]の行列から、画像の座標の係数を求める。
pub(crate) fn matrix_texture_transform(matrix: &MatrixD) -> Result<TextureTransform, CoreError> {
    check_matrix(matrix)?;
    let m = &matrix.m;
    let transform = [0, 1].map(|column| [m[0][column], m[1][column], m[2][column] + m[3][column]]);
    let transform = transform.map(|row| row.map(|value| value as f32));
    if (transform.as_flattened().iter()).all(|value| value.is_finite()) {
        Ok(transform)
    } else {
        Err(CoreError::NotRepresentable {
            value: "画像の座標の変換行列",
        })
    }
}

/// 3D描画だけで使う状態。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct State3d {
    /// ビュー座標を画面座標に変換する行列。
    pub(super) projection_viewport: MatrixD,
    pub(super) texture_transform: TextureTransform,
    /// 視点からの奥行きによるフォグと、高さによるフォグ。
    pub(super) fogs: [FogParam; 2],
    pub(super) surface: Surface,
    /// シャドウマップに描くなら`Some`。アルファがこの値より小さい画素を描かない。
    pub(super) shadow_alpha: Option<f32>,
    /// モデルのメッシュの、特別な描き方。シャドウマップに描くときは使わない。
    pub(super) effect: Option<MeshEffect>,
}

impl DrawState {
    /// カリングの設定も使う状態にする。原典の`DRAWPREP_CULLING`に当たる。
    pub(super) fn with_culling(mut self, setting: &DrawSetting) -> Self {
        self.rasterizer.culling = setting.depth_fog.culling;
        self
    }

    /// テクスチャアドレスモードの設定も使う状態にする。原典の`DRAWPREP_TEXADDRESS`に当たる。
    pub(super) fn with_texture_address(mut self, setting: &DrawSetting) -> Self {
        self.sampler.address = setting.depth_fog.texture_address[0];
        self
    }

    /// 2D描画の状態を、3D描画の状態にする。原典の`DRAWPREP_3D`と`DRAWPREP_FOG`に当たる。
    pub(super) fn into_3d(
        mut self,
        setting: &DrawSetting,
        transform: &Transform,
        surface: Surface,
    ) -> Self {
        let DepthFogSetting {
            z_3d,
            texture_transform,
            fog,
            vertical_fog,
            ..
        } = &setting.depth_fog;
        self.depth = z_3d.depth();
        self.rasterizer.z_bias = z_3d.bias();
        self.three_d = Some(State3d {
            projection_viewport: transform.projection_viewport,
            texture_transform: *texture_transform,
            fogs: [
                fog.param((0.0, -fog.density)),
                vertical_fog.param((vertical_fog.density_start, vertical_fog.density)),
            ],
            surface,
            shadow_alpha: None,
            effect: None,
        });
        self
    }

    /// 3D描画の状態を、シャドウマップに描く状態にする。
    ///
    /// Zバッファとブレンドの設定によらず、最も手前の深度が残るようにする。
    pub(super) fn into_shadow_map(mut self) -> Self {
        let copy = Self::copy();
        if let Some(state) = &mut self.three_d {
            state.surface.lighting = None;
            // 深度は混ぜられないので、透過して描くものは、アルファの半分を境に、影を落とすかどうかを決める。
            let is_opaque = self.blend.blend == copy.blend.blend;
            state.shadow_alpha = Some(if is_opaque { 0.0 } else { 0.5 });
        }
        self.blend = copy.blend;
        self.shader = copy.shader;
        self.depth = Some(DepthKey {
            cmp_type: CmpType::LessEqual,
            write: true,
        });
        self.rasterizer.z_bias = 0;
        self
    }
}

impl Dx {
    fn depth_fog(&self) -> DepthFogSetting {
        self.draw_setting().depth_fog
    }

    fn update_depth_fog(&self, update: impl FnOnce(&mut DepthFogSetting)) {
        self.update_draw_setting(|setting| update(&mut setting.depth_fog));
    }

    /// 失敗したときは、設定を変えない。
    fn try_update_fog(
        &self,
        update: impl FnOnce(&mut DepthFogSetting) -> Result<(), CoreError>,
    ) -> Result<(), Error> {
        let mut setting = self.depth_fog();
        update(&mut setting)?;
        self.update_depth_fog(|current| *current = setting);
        Ok(())
    }
}

/// Zバッファの設定です。
impl DxBuilder {
    /// Zバッファに、手前が1、奥が0の値を書き込むかを設定します。`SetUseReversedZ`に当たります。
    ///
    /// 32ビットの小数のZバッファ([`ZBufferBitDepth::Bit32`](crate::ZBufferBitDepth::Bit32))と
    /// 組み合わせると、遠くにあるものの前後を、より正確に判定できます。既定値は`false`です。
    ///
    /// 変わるのは、Zバッファの内部の値だけです。[`Dx::set_draw_z`]や[`Dx::conv_world_pos_to_screen_pos`]などのZ値は、
    /// この設定によらず、手前が0、奥が1です。[`Dx::set_z_buffer_cmp_type`]なども変える必要はありません。
    ///
    /// ```no_run
    /// use dxrust::{Dx, ZBufferBitDepth};
    ///
    /// # fn main() -> Result<(), dxrust::Error> {
    /// let dx = Dx::builder()
    ///     .use_reversed_z(true)
    ///     .z_buffer_bit_depth(ZBufferBitDepth::Bit32)
    ///     .init()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn use_reversed_z(mut self, reversed: bool) -> Self {
        self.graphics.device.reversed_z = reversed;
        self
    }
}

/// Zバッファ、カリング、テクスチャ座標、フォグの設定です。
///
/// 設定は、後から描くものに適用されます。描画を使わない設定でも、値を変えて取得できます。描画先を替えても残ります。
/// 失敗した関数は、何も変えません。
///
/// Zバッファの設定は、2D描画用と3D描画用の2つがあります。末尾に`_3d`が付く関数は3D描画用だけを、ほかの関数は両方を
/// 設定します。Z値は、手前が0、奥が1です。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx, front: &dxrust::Graph, back: &dxrust::Graph) -> Result<(), dxrust::Error> {
/// // 描く順によらず、`front`を手前に表示します。
/// dx.set_use_z_buffer_flag(true);
/// dx.set_write_z_buffer_flag(true);
/// dx.set_draw_z(0.1)?;
/// dx.draw_graph(0, 0, front, true)?;
/// dx.set_draw_z(0.5)?;
/// dx.draw_graph(20, 20, back, true)?;
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// `draw`の中の2D描画で、色の代わりにZバッファに書き込みます。
    /// `DrawGraphToZBuffer`などの、名前が`ToZBuffer`で終わる関数に当たります。
    ///
    /// 描く範囲を、好きな形に制限するために使います。描画先の色とアルファは変わりません。
    /// アルファが0の画素には書き込みません。画像の形に書き込むなら、`trans`を`true`にします。
    /// 文字列の形に書き込むには、[`Dx::draw_string_to_z_buffer`]なども使えます。
    ///
    /// `draw`の間は、[`Dx::set_use_z_buffer_flag`]などの2D描画用のZバッファの設定、[`Dx::set_draw_z`]、
    /// [`Dx::set_draw_blend_mode`]、[`Dx::set_draw_alpha_test`]の設定を変えます。これらと、3D描画用のZバッファの設定は、
    /// `draw`の中で変えても、終わると元に戻します。3D描画には使えません。
    ///
    /// 書き込んだ形を使うには、[`Dx::set_use_z_buffer_flag`]を`true`にして描きます。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, hole: &dxrust::Graph, scene: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::{Rect, ShapeStyle, WriteZMode, get_color};
    ///
    /// // 画面の全体に描けないようにしてから、`hole`の形の部分だけに描けるようにする。
    /// let white = get_color(255, 255, 255);
    /// dx.draw_to_z_buffer(WriteZMode::Mask, || {
    ///     dx.draw_box(Rect::new(0, 0, 640, 480), white, ShapeStyle::Fill)
    /// })?;
    /// dx.draw_to_z_buffer(WriteZMode::Clear, || dx.draw_graph(100, 100, hole, true))?;
    ///
    /// dx.set_use_z_buffer_flag(true);
    /// dx.draw_graph(0, 0, scene, true)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// `draw`が返した`Error`を、そのまま返します。このときも設定は元に戻します。
    /// 現在の描画先で使えるZバッファがなければ、何も書き込みません。
    #[doc(alias = "DrawGraphToZBuffer")]
    #[doc(alias = "DrawTurnGraphToZBuffer")]
    #[doc(alias = "DrawReverseGraphToZBuffer")]
    #[doc(alias = "DrawExtendGraphToZBuffer")]
    #[doc(alias = "DrawRotaGraphToZBuffer")]
    #[doc(alias = "DrawRotaGraph2ToZBuffer")]
    #[doc(alias = "DrawRotaGraph3ToZBuffer")]
    #[doc(alias = "DrawRotaGraphFastToZBuffer")]
    #[doc(alias = "DrawRotaGraphFast2ToZBuffer")]
    #[doc(alias = "DrawRotaGraphFast3ToZBuffer")]
    #[doc(alias = "DrawModiGraphToZBuffer")]
    #[doc(alias = "DrawBoxToZBuffer")]
    #[doc(alias = "DrawCircleToZBuffer")]
    #[doc(alias = "DrawTriangleToZBuffer")]
    #[doc(alias = "DrawQuadrangleToZBuffer")]
    #[doc(alias = "DrawRoundRectToZBuffer")]
    pub fn draw_to_z_buffer<R>(
        &self,
        mode: WriteZMode,
        draw: impl FnOnce() -> Result<R, Error>,
    ) -> Result<R, Error> {
        /// `draw`がパニックしても、設定を戻す。
        struct Restore<'a>(&'a Dx, DrawSetting);

        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                let Self(dx, old) = self;
                dx.update_draw_setting(|setting| {
                    setting.restore_blend(old);
                    setting.depth_fog.draw_z = old.depth_fog.draw_z;
                    setting.depth_fog.z_2d = old.depth_fog.z_2d;
                    // `set_use_z_buffer_flag`などは、3D描画の設定も変える。
                    setting.depth_fog.z_3d = old.depth_fog.z_3d;
                });
            }
        }

        let _restore = Restore(self, self.draw_setting());
        self.update_draw_setting(|setting| *setting = setting.to_z_buffer(mode));
        draw()
    }

    /// 2D描画と3D描画で、Zバッファを使うかを設定します。`SetUseZBufferFlag`に当たります。
    ///
    /// 使うと、描くもののZ値をZバッファの値と比べ、[`Dx::set_z_buffer_cmp_type`]の条件に合う画素だけを描きます。
    /// 既定値は`false`です。
    pub fn set_use_z_buffer_flag(&self, use_z_buffer: bool) {
        self.update_depth_fog(|setting| {
            setting.z_2d.use_buffer = use_z_buffer;
            setting.z_3d.use_buffer = use_z_buffer;
        });
    }

    /// 2D描画で、Zバッファを使うかを返します。
    pub fn use_z_buffer_flag(&self) -> bool {
        self.depth_fog().z_2d.use_buffer
    }

    /// 2D描画と3D描画で、描いた画素のZ値をZバッファに書き込むかを設定します。`SetWriteZBufferFlag`に当たります。
    ///
    /// [`Dx::set_use_z_buffer_flag`]が`false`なら、この設定によらず書き込みません。既定値は`false`です。
    pub fn set_write_z_buffer_flag(&self, write: bool) {
        self.update_depth_fog(|setting| {
            setting.z_2d.write = write;
            setting.z_3d.write = write;
        });
    }

    /// 2D描画で、Z値をZバッファに書き込むかを返します。
    pub fn write_z_buffer_flag(&self) -> bool {
        self.depth_fog().z_2d.write
    }

    /// 2D描画と3D描画で、描くもののZ値をZバッファの値と比べる方法を設定します。`SetZBufferCmpType`に当たります。
    ///
    /// 既定値は[`CmpType::LessEqual`]で、同じ位置か、より手前にあるものを描きます。
    pub fn set_z_buffer_cmp_type(&self, cmp_type: CmpType) {
        self.update_depth_fog(|setting| {
            setting.z_2d.cmp_type = cmp_type;
            setting.z_3d.cmp_type = cmp_type;
        });
    }

    /// 2D描画で、Z値を比べる方法を返します。
    pub fn z_buffer_cmp_type(&self) -> CmpType {
        self.depth_fog().z_2d.cmp_type
    }

    /// 2D描画と3D描画で、描くもののZ値をずらす量を設定します。`SetZBias`に当たります。
    ///
    /// 正の値では奥に、負の値では手前にずらします。画面での位置は変わりません。同じ面に重ねて描くときに、
    /// 前後を決めるために使います。
    ///
    /// 単位は、Zバッファで表せる最小の差です。32ビットの小数のZバッファでは、三角形のZバッファの値の最大値に応じて
    /// 変わります。既定値は0です。
    ///
    /// 点と、太さが1画素の線([`Dx::draw_line`]や、縁を滑らかにしない三角形と四角形の枠)には効きません。
    pub fn set_z_bias(&self, bias: i32) {
        self.update_depth_fog(|setting| {
            setting.z_2d.bias = bias;
            setting.z_3d.bias = bias;
        });
    }

    /// 2D描画で、Z値をずらす量を返します。
    pub fn z_bias(&self) -> i32 {
        self.depth_fog().z_2d.bias
    }

    /// 3D描画だけで、Zバッファを使うかを設定します。`SetUseZBuffer3D`に当たります。
    ///
    /// [`Dx::set_use_z_buffer_flag`]を参照してください。
    pub fn set_use_z_buffer_3d(&self, use_z_buffer: bool) {
        self.update_depth_fog(|setting| setting.z_3d.use_buffer = use_z_buffer);
    }

    /// 3D描画で、Zバッファを使うかを返します。
    pub fn use_z_buffer_3d(&self) -> bool {
        self.depth_fog().z_3d.use_buffer
    }

    /// 3D描画だけで、描いた画素のZ値をZバッファに書き込むかを設定します。`SetWriteZBuffer3D`に当たります。
    ///
    /// [`Dx::set_write_z_buffer_flag`]を参照してください。
    pub fn set_write_z_buffer_3d(&self, write: bool) {
        self.update_depth_fog(|setting| setting.z_3d.write = write);
    }

    /// 3D描画で、Z値をZバッファに書き込むかを返します。
    pub fn write_z_buffer_3d(&self) -> bool {
        self.depth_fog().z_3d.write
    }

    /// 3D描画だけで、描くもののZ値をZバッファの値と比べる方法を設定します。`SetZBufferCmpType3D`に当たります。
    ///
    /// [`Dx::set_z_buffer_cmp_type`]を参照してください。
    pub fn set_z_buffer_cmp_type_3d(&self, cmp_type: CmpType) {
        self.update_depth_fog(|setting| setting.z_3d.cmp_type = cmp_type);
    }

    /// 3D描画で、Z値を比べる方法を返します。
    pub fn z_buffer_cmp_type_3d(&self) -> CmpType {
        self.depth_fog().z_3d.cmp_type
    }

    /// 3D描画だけで、描くもののZ値をずらす量を設定します。`SetZBias3D`に当たります。
    ///
    /// [`Dx::set_z_bias`]を参照してください。
    pub fn set_z_bias_3d(&self, bias: i32) {
        self.update_depth_fog(|setting| setting.z_3d.bias = bias);
    }

    /// 3D描画で、Z値をずらす量を返します。
    pub fn z_bias_3d(&self) -> i32 {
        self.depth_fog().z_3d.bias
    }

    /// 2D描画で描くもののZ値を設定します。`SetDrawZ`に当たります。既定値は0.2です。
    ///
    /// 手前が0、奥が1です。[`Dx::set_transform_to_2d`]の行列では変わりません。
    ///
    /// # Errors
    ///
    /// 0以上1以下でない値と非数では、[`CoreError::InvalidArgument`]を返します。
    pub fn set_draw_z(&self, z: f32) -> Result<(), Error> {
        self.enter();
        if !(0.0..=1.0).contains(&z) {
            let reason = "0以上1以下の値にしてください";
            return Err(CoreError::invalid_argument("z", reason).into());
        }
        self.update_depth_fog(|setting| setting.draw_z = z);
        Ok(())
    }

    /// 2D描画で描くもののZ値を返します。
    pub fn draw_z(&self) -> f32 {
        self.depth_fog().draw_z
    }

    /// 描かないポリゴンの向きを設定します。`SetUseBackCulling`と`SetUseCullingFlag`に当たります。
    ///
    /// ポリゴンの描画に使います。[`Dx::draw_graph`]などの画像の描画では使いません。既定値は[`Culling::None`]です。
    #[doc(alias = "SetUseCullingFlag")]
    pub fn set_use_back_culling(&self, culling: Culling) {
        self.update_depth_fog(|setting| setting.culling = culling);
    }

    /// 描かないポリゴンの向きを返します。`GetUseBackCulling`に当たります。
    pub fn use_back_culling(&self) -> Culling {
        self.depth_fog().culling
    }

    /// 画像の座標が0から1の範囲の外にあるときの扱いを設定します。`SetTextureAddressMode`に当たります。
    ///
    /// `stage`は、シェーダーで使う画像の番号で、0から15です。`None`なら、すべてを設定します。
    /// シェーダーを指定しない描画では、0番の設定を使います。
    ///
    /// ポリゴンの描画に使います。[`Dx::draw_graph`]などの画像の描画では使いません。
    /// 既定値は[`TextureAddressMode::Clamp`]です。
    ///
    /// # Errors
    ///
    /// `stage`が15より大きいとき、[`CoreError::InvalidArgument`]を返します。
    pub fn set_texture_address_mode(
        &self,
        mode: TextureAddressMode,
        stage: Option<usize>,
    ) -> Result<(), Error> {
        self.set_texture_address_mode_uv(mode, mode, stage)
    }

    /// 画像の座標が0から1の範囲の外にあるときの扱いを、U方向とV方向に分けて設定します。
    /// `SetTextureAddressModeUV`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_texture_address_mode`]と同じです。
    pub fn set_texture_address_mode_uv(
        &self,
        mode_u: TextureAddressMode,
        mode_v: TextureAddressMode,
        stage: Option<usize>,
    ) -> Result<(), Error> {
        self.enter();
        if let Some(stage) = stage {
            check_stage(stage)?;
        }
        self.update_depth_fog(|setting| match stage {
            Some(stage) => setting.texture_address[stage] = [mode_u, mode_v],
            None => setting.texture_address = [[mode_u, mode_v]; STAGE_NUM],
        });
        Ok(())
    }

    /// 画像の座標が0から1の範囲の外にあるときの扱いを、U方向、V方向の順で返します。
    ///
    /// # Errors
    ///
    /// `stage`が15より大きいとき、[`CoreError::InvalidArgument`]を返します。
    pub fn texture_address_mode(
        &self,
        stage: usize,
    ) -> Result<(TextureAddressMode, TextureAddressMode), Error> {
        self.enter();
        check_stage(stage)?;
        Ok(self.depth_fog().texture_address[stage].into())
    }

    /// 3D描画で、画像の座標を変換する方法を設定します。`SetTextureAddressTransform`に当たります。
    ///
    /// `rotation_center`を中心に`rotation`ラジアン回転し、`translation`を足してから、`scale`を掛けます。
    /// 画像の座標は、左上が(0, 0)、右下が(1, 1)です。回転する向きは、U軸からV軸です。
    ///
    /// # Errors
    ///
    /// 有限でない値があれば[`CoreError::InvalidArgument`]、結果が`f32`で表せなければ
    /// [`CoreError::NotRepresentable`]を返します。
    pub fn set_texture_address_transform(
        &self,
        translation: Float2,
        scale: Float2,
        rotation_center: Float2,
        rotation: f32,
    ) -> Result<(), Error> {
        self.enter();
        let transform = texture_transform(translation, scale, rotation_center, rotation)?;
        self.update_depth_fog(|setting| setting.texture_transform = transform);
        Ok(())
    }

    /// 3D描画で、画像の座標に掛ける行列を設定します。`SetTextureAddressTransformMatrix`に当たります。
    ///
    /// `(u, v, 1, 1)`を行列に左から掛け、結果の1番目と2番目の成分を使います。平行移動の量は、3行目と4行目の
    /// どちらにも置けます。両方にあれば足します。
    ///
    /// # Errors
    ///
    /// 要素に無限大や非数があれば[`CoreError::InvalidArgument`]、結果が`f32`で表せなければ
    /// [`CoreError::NotRepresentable`]を返します。
    pub fn set_texture_address_transform_matrix(
        &self,
        matrix: impl Into<MatrixD>,
    ) -> Result<(), Error> {
        self.enter();
        let transform = matrix_texture_transform(&matrix.into())?;
        self.update_depth_fog(|setting| setting.texture_transform = transform);
        Ok(())
    }

    /// 3D描画で、画像の座標をそのまま使うように戻します。`ResetTextureAddressTransform`に当たります。
    pub fn reset_texture_address_transform(&self) {
        self.update_depth_fog(|setting| setting.texture_transform = IDENTITY_TEXTURE_TRANSFORM);
    }

    /// 3D描画で、視点からの奥行きによるフォグを使うかを設定します。`SetFogEnable`に当たります。
    ///
    /// フォグは、遠くにあるものほど、[`Dx::set_fog_color`]の色に近付けます。距離は、ビュー座標のZ座標です。
    /// 既定値は`false`です。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// // 視点からの奥行きが500から2000までの間で、だんだん灰色になります。
    /// dx.set_fog_enable(true);
    /// dx.set_fog_color(128, 128, 128);
    /// dx.set_fog_start_end(500.0, 2000.0)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn set_fog_enable(&self, enable: bool) {
        self.update_depth_fog(|setting| setting.fog.enable = enable);
    }

    /// 奥行きによるフォグを使うかを返します。`GetFogEnable`に当たります。
    pub fn fog_enable(&self) -> bool {
        self.depth_fog().fog.enable
    }

    /// 奥行きによるフォグの、濃さの決め方を設定します。`SetFogMode`に当たります。
    ///
    /// 既定値は[`FogMode::Linear`]です。
    pub fn set_fog_mode(&self, mode: FogMode) {
        self.update_depth_fog(|setting| setting.fog.mode = mode);
    }

    /// 奥行きによるフォグの、濃さの決め方を返します。`GetFogMode`に当たります。
    pub fn fog_mode(&self) -> FogMode {
        self.depth_fog().fog.mode
    }

    /// 奥行きによるフォグの色を設定します。`SetFogColor`に当たります。既定値はすべて255です。
    pub fn set_fog_color(&self, red: u8, green: u8, blue: u8) {
        self.update_depth_fog(|setting| setting.fog.color = [red, green, blue]);
    }

    /// 奥行きによるフォグの色を、赤、緑、青の順で返します。`GetFogColor`に当たります。
    pub fn fog_color(&self) -> (u8, u8, u8) {
        self.depth_fog().fog.color.into()
    }

    /// 奥行きによるフォグの、始まりと終わりの距離を設定します。`SetFogStartEnd`に当たります。
    ///
    /// [`FogMode::Linear`]で使います。`start`では元の色のまま、`end`ではフォグの色だけになります。
    /// 既定値は0と1500です。`end`を`start`より小さくすると、近いほど濃くなります。
    ///
    /// # Errors
    ///
    /// 有限でない値と、2つの差が0か、極端に小さいか、極端に大きい(約8.5e37を超える)ときは、[`CoreError::InvalidArgument`]を返します。
    pub fn set_fog_start_end(&self, start: f32, end: f32) -> Result<(), Error> {
        self.try_update_fog(|setting| setting.fog.set_start_end(start, end))
    }

    /// 奥行きによるフォグの、始まりと終わりの距離を返します。`GetFogStartEnd`に当たります。
    pub fn fog_start_end(&self) -> (f32, f32) {
        let fog = self.depth_fog().fog;
        (fog.start, fog.end)
    }

    /// 奥行きによるフォグの密度を設定します。`SetFogDensity`に当たります。
    ///
    /// [`FogMode::Exp`]と[`FogMode::Exp2`]で使います。既定値は1です。
    ///
    /// # Errors
    ///
    /// 負の値と有限でない値では、[`CoreError::InvalidArgument`]を返します。
    pub fn set_fog_density(&self, density: f32) -> Result<(), Error> {
        self.try_update_fog(|setting| {
            if !(density.is_finite() && density >= 0.0) {
                let reason = "0以上の有限の値にしてください";
                return Err(CoreError::invalid_argument("density", reason));
            }
            setting.fog.density = density;
            Ok(())
        })
    }

    /// 奥行きによるフォグの密度を返します。`GetFogDensity`に当たります。
    pub fn fog_density(&self) -> f32 {
        self.depth_fog().fog.density
    }

    /// 3D描画で、高さによるフォグを使うかを設定します。`SetVerticalFogEnable`に当たります。
    ///
    /// ワールド座標のY座標に応じて、[`Dx::set_vertical_fog_color`]の色に近付けます。奥行きによるフォグと
    /// 同時に使えます。このときは、高さによるフォグが手前にかかります。既定値は`false`です。
    pub fn set_vertical_fog_enable(&self, enable: bool) {
        self.update_depth_fog(|setting| setting.vertical_fog.enable = enable);
    }

    /// 高さによるフォグを使うかを返します。`GetVerticalFogEnable`に当たります。
    pub fn vertical_fog_enable(&self) -> bool {
        self.depth_fog().vertical_fog.enable
    }

    /// 高さによるフォグの、濃さの決め方を設定します。`SetVerticalFogMode`に当たります。
    ///
    /// 既定値は[`FogMode::Linear`]です。
    pub fn set_vertical_fog_mode(&self, mode: FogMode) {
        self.update_depth_fog(|setting| setting.vertical_fog.mode = mode);
    }

    /// 高さによるフォグの、濃さの決め方を返します。`GetVerticalFogMode`に当たります。
    pub fn vertical_fog_mode(&self) -> FogMode {
        self.depth_fog().vertical_fog.mode
    }

    /// 高さによるフォグの色を設定します。`SetVerticalFogColor`に当たります。既定値はすべて255です。
    pub fn set_vertical_fog_color(&self, red: u8, green: u8, blue: u8) {
        self.update_depth_fog(|setting| setting.vertical_fog.color = [red, green, blue]);
    }

    /// 高さによるフォグの色を、赤、緑、青の順で返します。`GetVerticalFogColor`に当たります。
    pub fn vertical_fog_color(&self) -> (u8, u8, u8) {
        self.depth_fog().vertical_fog.color.into()
    }

    /// 高さによるフォグの、始まりと終わりの高さを設定します。`SetVerticalFogStartEnd`に当たります。
    ///
    /// [`FogMode::Linear`]で使います。`start`の高さでは元の色のまま、`end`の高さではフォグの色だけになります。
    /// `start`を`end`より大きくすると、低いほど濃くなります。既定値は0と1です。
    ///
    /// # Errors
    ///
    /// [`Dx::set_fog_start_end`]と同じです。
    pub fn set_vertical_fog_start_end(&self, start: f32, end: f32) -> Result<(), Error> {
        self.try_update_fog(|setting| setting.vertical_fog.set_start_end(start, end))
    }

    /// 高さによるフォグの、始まりと終わりの高さを返します。`GetVerticalFogStartEnd`に当たります。
    pub fn vertical_fog_start_end(&self) -> (f32, f32) {
        let fog = self.depth_fog().vertical_fog;
        (fog.start, fog.end)
    }

    /// 高さによるフォグの、始まりの高さと密度を設定します。`SetVerticalFogDensity`に当たります。
    ///
    /// [`FogMode::Exp`]と[`FogMode::Exp2`]で使います。`density`が正なら`start`より低いほど、負なら`start`より
    /// 高いほど濃くなります。距離は`start`との差です。既定値は0と1です。
    ///
    /// # Errors
    ///
    /// 有限でない値では、[`CoreError::InvalidArgument`]を返します。
    pub fn set_vertical_fog_density(&self, start: f32, density: f32) -> Result<(), Error> {
        self.try_update_fog(|setting| {
            check_finite("start", start)?;
            check_finite("density", density)?;
            setting.vertical_fog.density_start = start;
            setting.vertical_fog.density = density;
            Ok(())
        })
    }

    /// 高さによるフォグの、始まりの高さと密度を返します。`GetVerticalFogDensity`に当たります。
    pub fn vertical_fog_density(&self) -> (f32, f32) {
        let fog = self.depth_fog().vertical_fog;
        (fog.density_start, fog.density)
    }
}

fn check_stage(stage: usize) -> Result<(), CoreError> {
    if stage < STAGE_NUM {
        Ok(())
    } else {
        Err(CoreError::invalid_argument(
            "stage",
            "15以下の値にしてください",
        ))
    }
}
