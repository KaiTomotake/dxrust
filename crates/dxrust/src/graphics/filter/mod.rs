//! 画像のフィルター。
//!
//! 種類と引数は`GraphFilter`にまとめる。種類ごとの1回の計算は、`Pass`にして`Graphics::draw_filter`に渡す。
//! 何回かに分ける計算は、途中の結果を作業用のテクスチャに描き、最後の計算だけを`Graphics::draw_filter`に渡す。
//! 書き込み先への直接の描画と、作業用のテクスチャの使い分けは、`Graphics::draw_filter`が行う。

mod color;
mod graph_blend;
mod spatial;

use std::rc::Rc;

use dxrust_core::{
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    ColorU8,
    Error as CoreError,
    ImageError,
    TextureFormat,
};
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;

pub use self::graph_blend::{GraphBlend, GraphBlendScalingFilterMode, RgbaSelect};
use super::{
    Graphics,
    batch::{Blit, Effect, EffectConstants},
    blend::BlendMode,
    graph::{Graph, GraphResource, GraphTexture, image_error},
    graph_options::GraphOptions,
    render_target::{DrawScreen, ScreenOptions},
    screen::Screen,
    shader::EffectShader,
    state::{DrawMode, SamplerKey},
};
use crate::{Dx, Error, Rect, app::Inner};

/// フィルターと画像の合成が使う、すべてのシェーダー。
#[cfg(feature = "testing")]
pub(super) fn shaders() -> impl Iterator<Item = EffectShader> {
    color::shaders()
        .chain(spatial::shaders())
        .chain(graph_blend::shaders())
}

/// 画像に掛けるフィルターの種類と引数です。[`Dx::graph_filter`]などに渡します。DxLibの`DX_GRAPH_FILTER_…`に当たります。
///
/// # 明るさ
///
/// 色から求める「輝度」は、赤×0.299+緑×0.587+青×0.114です。色と輝度は、0が最も暗く、255が最も明るい値です。
///
/// # 乗算済みアルファ
///
/// `premul_alpha`には、画像の色にアルファが掛かっているか([`GraphOptions::premul_alpha`]など)を指定します。
/// `true`なら、色をアルファで割ってから処理し、結果に、結果のアルファを掛けます。
/// 指定する色は、どちらでも、アルファを掛ける前の値にします。
/// アルファが0.001より小さい画素の色は、黒とみなします。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx, photo: &dxrust::Graph) -> Result<(), dxrust::Error> {
/// use dxrust::GraphFilter;
///
/// // セピア調にする。
/// dx.graph_filter(photo, &GraphFilter::Mono { cb: -60, cr: 7 })?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum GraphFilter {
    /// 輝度だけを残し、色味を付けます。`cb`と`cr`が0なら、白黒になります。
    #[doc(alias = "DX_GRAPH_FILTER_MONO")]
    Mono {
        /// 青の色差。大きいほど青く、小さいほど黄色くなります。-255から255の範囲に収めます。
        cb: i32,
        /// 赤の色差。大きいほど赤く、小さいほど緑になります。-255から255の範囲に収めます。
        cr: i32,
    },
    /// 輝度が`threshold`より小さいか大きい画素を除きます。輝度が`threshold`と等しい画素は、除きません。
    #[doc(alias = "DX_GRAPH_FILTER_BRIGHT_CLIP")]
    #[doc(alias = "DX_GRAPH_FILTER_PMA_BRIGHT_CLIP")]
    BrightClip {
        /// 除く画素。
        clip_type: BrightClipType,
        /// 基準の輝度。
        threshold: u8,
        /// 除いた画素に書き込む色。`None`なら、書き込み先の画素を変えません。
        fill: Option<ColorU8>,
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 明度が`min`の色を黒、`max`の色を白にし、その間を引き伸ばします。色相と彩度は変えません。
    ///
    /// 明度は、最も大きい成分と最も小さい成分の平均です。`min`が`max`より大きければ、明暗を反転します。
    /// `min`は254以下、`max`は1以上に収め、それでも等しければ`max`を1大きくします。
    #[doc(alias = "DX_GRAPH_FILTER_BRIGHT_SCALE")]
    #[doc(alias = "DX_GRAPH_FILTER_PMA_BRIGHT_SCALE")]
    BrightScale {
        /// 黒にする明度。
        min: u8,
        /// 白にする明度。
        max: u8,
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 色相、彩度、明るさを変えます。明るさ、彩度、色相の順に変えます。
    #[doc(alias = "DX_GRAPH_FILTER_HSB")]
    #[doc(alias = "DX_GRAPH_FILTER_PMA_HSB")]
    Hsb {
        /// 色相の変え方。
        hue: HueType,
        /// 彩度の変化。0なら変えません。-255で灰色になり、255で彩度を6倍にします。-255から255の範囲に収めます。
        saturation: i32,
        /// 明るさの変化。0なら変えません。-255で黒、255で白になります。-255から255の範囲に収めます。
        bright: i32,
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 色を反転します。アルファは変えません。
    #[doc(alias = "DX_GRAPH_FILTER_INVERT")]
    #[doc(alias = "DX_GRAPH_FILTER_PMA_INVERT")]
    Invert {
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 赤、緑、青のそれぞれの、`min`から`max`の値を、`after_min`から`after_max`に引き伸ばします。
    ///
    /// `min`以下の値は`after_min`に、`max`以上の値は`after_max`になります。
    /// `min`が`max`より大きければ`max`と、`after_min`が`after_max`より大きければ`after_max`と等しくみなします。
    /// `min`と`max`が等しければ、それより大きい値だけを`after_max`にします。
    #[doc(alias = "DX_GRAPH_FILTER_LEVEL")]
    #[doc(alias = "DX_GRAPH_FILTER_PMA_LEVEL")]
    Level {
        /// 変換前の下限。
        min: u8,
        /// 変換前の上限。
        max: u8,
        /// 中間の明るさの補正。100なら補正しません。大きいほど明るくなります。0は指定できません。
        gamma: u32,
        /// 変換後の下限。
        after_min: u8,
        /// 変換後の上限。
        after_max: u8,
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 輝度が`threshold`より大きい画素を`high`、ほかを`low`の色とアルファにします。
    #[doc(alias = "DX_GRAPH_FILTER_TWO_COLOR")]
    #[doc(alias = "DX_GRAPH_FILTER_PMA_TWO_COLOR")]
    TwoColor {
        /// 基準の輝度。
        threshold: u8,
        /// 暗い画素の色。
        low: ColorU8,
        /// 明るい画素の色。
        high: ColorU8,
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 輝度を、`map`の1番上の行の色に置き換えます。左端が最も暗い画素、右端が最も明るい画素の色です。
    ///
    /// アルファは、画像と`map`のアルファの積になります。`premul_alpha`は、`map`にも適用します。
    #[doc(alias = "DX_GRAPH_FILTER_GRADIENT_MAP")]
    #[doc(alias = "DX_GRAPH_FILTER_PMA_GRADIENT_MAP")]
    GradientMap {
        /// 256画素の幅があれば、輝度の1段階ごとに色を指定できます。
        map: Graph,
        /// `true`なら、`map`を左右反転して使います。
        reverse: bool,
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 色とアルファが`target`と等しい画素を、`next`にします。
    ///
    /// 比べる色に小数があれば、差が0.5より小さいときに等しいとみなします。8ビットより細かい値を持つ画像や、
    /// `premul_alpha`が`true`で色をアルファで割ったときに、小数になります。
    #[doc(alias = "DX_GRAPH_FILTER_REPLACEMENT")]
    #[doc(alias = "DX_GRAPH_FILTER_PMA_REPLACEMENT")]
    Replacement {
        /// 置き換える色。
        target: ColorU8,
        /// 置き換えた後の色。
        next: ColorU8,
        /// 画像の色にアルファが掛かっているか。
        premul_alpha: bool,
    },
    /// 色にアルファを掛け、乗算済みアルファの画像にします。
    #[doc(alias = "DX_GRAPH_FILTER_PREMUL_ALPHA")]
    PremulAlpha,
    /// 乗算済みアルファの画像の色をアルファで割り、通常の画像にします。
    #[doc(alias = "DX_GRAPH_FILTER_INTERP_ALPHA")]
    InterpAlpha,
    /// YUVの色をRGBに変換します。赤の成分をY、緑をU、青をVとみなします。
    ///
    /// 輝度は16から235、色差は16から240の範囲で表した値(ITU-R BT.601)です。
    #[doc(alias = "DX_GRAPH_FILTER_YUV_TO_RGB")]
    #[doc(alias = "DX_GRAPH_FILTER_Y2UV1_TO_RGB")]
    #[doc(alias = "DX_GRAPH_FILTER_YUV_TO_RGB_RRA")]
    #[doc(alias = "DX_GRAPH_FILTER_Y2UV1_TO_RGB_RRA")]
    YuvToRgb {
        /// 赤の成分をU、緑をVとみなす画像。`None`なら、元の画像の緑と青を使います。
        ///
        /// 幅と高さは、それぞれ元の画像の1倍、2分の1、4分の1のどれかにします。割り切れなければ、切り捨てても切り上げてもかまいません。
        /// 小さい画像で、2つの倍率に当てはまるときは、大きい倍率とみなします。
        uv: Option<Graph>,
        /// `true`なら、元の画像の左半分だけを変換し、右半分の同じ位置の画素を変換した赤の値を、アルファにします。
        /// `false`なら、アルファは255になります。
        right_alpha: bool,
    },
    /// 成分ごとに、`pre_sub`を引いてから`scale`を掛けます。1.0が255に当たります。
    ///
    /// 小数の画像([`ScreenOptions::channel_format`])では、結果を0から1の範囲に収めません。
    #[doc(alias = "DX_GRAPH_FILTER_FLOAT_COLOR_SCALE")]
    FloatColorScale {
        /// 掛ける値。
        scale: ColorF,
        /// 引く値。
        pre_sub: ColorF,
    },
    /// 周りの画素を、近いほど大きい重みで平均してぼかします。
    ///
    /// 色とアルファを別々に平均します。透明な画素の色が混ざらないようにするには、乗算済みアルファの画像を使います。
    #[doc(alias = "DX_GRAPH_FILTER_GAUSS")]
    Gauss {
        /// 使う画素の範囲。
        pixel_width: GaussPixelWidth,
        /// ぼかしの強さ。0ならぼかしません。100なら、標準偏差がおよそ2画素になり、4倍にするごとに2倍になります。
        ///
        /// `pixel_width`の範囲に収まらない部分は、使わずに残りの重みを大きくします。
        param: u32,
    },
    /// 縦と横を`div`分の1に縮小します。`div`×`div`画素の平均を、1画素に書き込みます。
    ///
    /// 指定した範囲を左上から`div`画素ずつに分け、余った右と下の画素は使いません。
    /// 一部が画像からはみ出す組も、書き込みません。
    ///
    /// 元の画像と書き込み先が同じ画像なら、元の範囲の全体を透明な黒にしてから、結果を書き込みます。
    /// 書き込む画素が1つもなければ、透明な黒にもしません。
    #[doc(alias = "DX_GRAPH_FILTER_DOWN_SCALE")]
    DownScale {
        /// 縮小する割合。
        div: DownScaleDiv,
    },
    /// 色の差が大きい境界を残して、ぼかします。アルファは変えません。
    ///
    /// 縦と横に9画素ずつの範囲を、色が近いほど大きい重みで平均します。
    ///
    /// 機能レベル10.0以上のデバイスで使えます。
    #[doc(alias = "DX_GRAPH_FILTER_BILATERAL_BLUR")]
    #[doc(alias = "DX_GRAPH_FILTER_PMA_BILATERAL_BLUR")]
    BilateralBlur {
        /// 画像の色にアルファが掛かっているか。`true`なら、周りの画素の重みに、色のない画素を含めません。
        premul_alpha: bool,
    },
    /// 指定した範囲を、双3次補間で`width`×`height`画素に拡大か縮小をします。
    ///
    /// 境界をはっきりさせるため、元の画像にない、より明るい色や暗い色ができることがあります。
    /// 縮小では、縦と横に4画素ずつしか使わないので、2分の1より小さくするとちらつきやすくなります。
    #[doc(alias = "DX_GRAPH_FILTER_BICUBIC_SCALE")]
    BicubicScale {
        /// 書き込む幅。0は指定できません。
        width: u32,
        /// 書き込む高さ。0は指定できません。
        height: u32,
    },
    /// 指定した範囲を、Lanczos-3補間で`width`×`height`画素に拡大か縮小をします。
    ///
    /// 縦と横に6画素ずつを使い、[`GraphFilter::BicubicScale`]より細かい模様を残します。ほかの性質は同じです。
    ///
    /// 機能レベル9.3以上のデバイスで使えます。
    #[doc(alias = "DX_GRAPH_FILTER_LANCZOS3_SCALE")]
    Lanczos3Scale {
        /// 書き込む幅。0は指定できません。
        width: u32,
        /// 書き込む高さ。0は指定できません。
        height: u32,
    },
    /// 物の隅やすき間を暗くします(SSAO)。結果のアルファは255になります。
    ///
    /// 元の画像には、画素ごとの面の向き(法線)を入れます。向きはビュー座標で表し、X、Y、Z座標の-1から1を、
    /// 赤、緑、青の0から255にします。長さは1でなくてもかまいません。すべての座標がほぼ0の画素は、暗くしません。
    ///
    /// `color_with_depth`のZバッファと、現在のカメラの設定から、画素ごとの位置を求めます。カメラは、
    /// `color_with_depth`を描画先にしてから設定し、それを使って描いた後も、同じ設定のままにします。
    /// 既定では、描画先を変えるとカメラが既定の状態に戻るので、同じカメラを設定し直してください。
    /// 設定したときの描画先と`color_with_depth`の大きさが違えば、描画先の全体に映る範囲が、
    /// `color_with_depth`の全体に映るものとみなします。そのため、縦横比が同じ描画先で設定します。
    ///
    /// 画素ごとに、面の手前の、半径`kernel_radius`の半球の中の64か所を調べます。描かれているものより奥にある場所を、
    /// 遮られているとみなし、その数に応じて暗くします。
    ///
    /// 機能レベル10.0以上のデバイスで使えます。
    #[doc(alias = "DX_GRAPH_FILTER_SSAO")]
    Ssao {
        /// 暗くする画像。元の画像と同じ大きさで、マルチサンプルでないZバッファを持つものにします。
        color_with_depth: Graph,
        /// 調べる半径。ビュー座標の長さです。
        kernel_radius: f32,
        /// 遮られているとみなす、奥行きの差の下限。画面の中央での、手前のクリップ面から奥のクリップ面までを1とします。
        ///
        /// 平らな面が、計算の誤差で暗くなるのを防ぎます。
        min_distance: f32,
        /// 遮られているとみなす、奥行きの差の上限。単位は`min_distance`と同じです。
        ///
        /// 遠く離れた手前の物の周りが、暗くなるのを防ぎます。
        max_distance: f32,
        /// 遮られた割合に掛ける値。掛けた結果を1から引いて、0から1の範囲に収めたものが、明るさになります。
        strength: f32,
        /// 明るさが0の画素の色。明るさが1なら、`color_with_depth`の色のままです。アルファは使いません。
        occlusion_color: ColorU8,
        /// 明るさを累乗する指数。大きいほど暗くなります。負の値は指定できません。
        occlusion_power: f32,
    },
}

/// [`GraphFilter::Gauss`]で使う画素の範囲です。広いほど、強いぼかしでも滑らかになり、重くなります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GaussPixelWidth {
    /// 上下左右に6画素ずつ。
    Pixel8,
    /// 上下左右に14画素ずつ。
    Pixel16,
    /// 上下左右に30画素ずつ。
    Pixel32,
}

/// [`GraphFilter::DownScale`]で縮小する割合です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DownScaleDiv {
    /// 縮小しません。
    Div1,
    /// 2分の1。
    Div2,
    /// 4分の1。
    Div4,
    /// 8分の1。
    Div8,
}

impl DownScaleDiv {
    fn value(self) -> u32 {
        match self {
            Self::Div1 => 1,
            Self::Div2 => 2,
            Self::Div4 => 4,
            Self::Div8 => 8,
        }
    }
}

/// [`GraphFilter::BrightClip`]で除く画素です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrightClipType {
    /// 基準より暗い画素。
    #[doc(alias = "DX_CMP_LESS")]
    Less,
    /// 基準より明るい画素。
    #[doc(alias = "DX_CMP_GREATER")]
    Greater,
}

/// [`GraphFilter::Hsb`]の色相の変え方です。値の単位は度で、0が赤、120が緑、240が青です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HueType {
    /// 元の色相に足す値。-180から180の範囲に収めます。0なら変えません。
    Relative(i32),
    /// すべての画素の色相。0から360の範囲に収めます。
    Absolute(i32),
}

/// [`Dx::graph_filter_blt`]や[`Dx::graph_blend_blt`]などが、フィルターか合成の結果を書き込む方法です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GraphFilterBltBlendMode {
    /// 混ぜずに、色もアルファも置き換えます。
    #[default]
    #[doc(alias = "DX_BLENDMODE_NOBLEND")]
    NoBlend,
    /// 結果のアルファを不透明度として、書き込み先の画素と混ぜます。
    #[doc(alias = "DX_BLENDMODE_ALPHA")]
    Alpha,
}

/// 1回の描画で行う、フィルターか合成の計算。
struct Pass {
    shader: EffectShader,
    constants: EffectConstants,
    sub_texture: Option<SubTexture>,
    /// シェーダーの`s1`のサンプラー。使わなければ`None`。
    sub_sampler: Option<SamplerKey>,
    /// 画素の間の色の決め方。
    draw_mode: DrawMode,
    /// 書き込まない画素があるか。
    discards: bool,
}

/// 2つ目に読む画像。
#[derive(Clone)]
enum SubTexture {
    Graph(Rc<GraphTexture>),
    /// Zバッファを読むためのビュー。
    Depth(ID3D11ShaderResourceView),
}

/// 読む範囲と、書き込む範囲。大きさが違えば、拡大か縮小をする。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Region {
    /// 左、上、右、下の座標。
    source: [f64; 4],
    dest: Rect,
}

impl Region {
    /// `rect`を、同じ大きさで`(x, y)`に写す範囲。
    fn same_size(rect: Rect, (x, y): (i32, i32)) -> Self {
        let (width, height) = (rect.width() as i32, rect.height() as i32);
        Self {
            source: edges(rect),
            dest: Rect::new(x, y, x + width, y + height),
        }
    }

    /// 読む座標に`source`の左上、書き込む座標に`dest`の左上の座標を足す。
    fn offset(self, source: Rect, dest: Rect) -> Self {
        let [left, top, right, bottom] = self.source;
        let (x, y) = (f64::from(source.left), f64::from(source.top));
        Self {
            source: [left + x, top + y, right + x, bottom + y],
            dest: offset(self.dest, dest.left, dest.top),
        }
    }
}

/// `rect`の左、上、右、下の座標。
fn edges(rect: Rect) -> [f64; 4] {
    [rect.left, rect.top, rect.right, rect.bottom].map(f64::from)
}

fn offset(rect: Rect, x: i32, y: i32) -> Rect {
    Rect::new(rect.left + x, rect.top + y, rect.right + x, rect.bottom + y)
}

/// 作業用のテクスチャの用途。
#[derive(Debug, Clone, Copy)]
enum Work {
    /// 直接描けない画像に書き込む前の結果。
    Dest,
    /// 途中の結果。
    First,
    /// `First`と同時に使う、途中の結果。
    Second,
}

/// `Work`の種類の数。
pub(super) const WORK_NUM: usize = 3;

/// フィルターごとの計算。
enum Plan {
    /// 画素ごとの、1回の計算。
    Color(Box<Pass>),
    Spatial(spatial::Filter),
}

/// フィルターの結果を書き込む先。
enum Dest {
    /// 裏画面。
    Screen(Screen),
    Graph(Rc<GraphTexture>),
}

/// 書き込む先と、書き込む方法。
struct FilterDest {
    target: Dest,
    /// `target`のテクスチャか画面のうち、書き込める範囲。
    area: Rect,
    blend_mode: GraphFilterBltBlendMode,
    /// 元の画像と同じ画像か。
    same_graph: bool,
}

impl FilterDest {
    /// `dest`に書き込めなければ`Error`を返す。
    fn new(
        inner: &Inner,
        graphics: &Graphics,
        source: &GraphResource,
        dest: DrawScreen,
    ) -> Result<Self, Error> {
        let blend_mode = inner.graphics.filter_blend_mode.get();
        match dest.normalized() {
            DrawScreen::GraphSurface(_) => {
                let reason = "最初の面の、最も大きいミップマップのほかは指定できません";
                Err(CoreError::invalid_argument("dest", reason).into())
            }
            DrawScreen::External(_) => {
                let reason = "Direct3D 11のビューは指定できません";
                Err(CoreError::invalid_argument("dest", reason).into())
            }
            DrawScreen::Graph(dest) => {
                let dest = dest.get(inner)?;
                check_not_cube_map("dest", dest)?;
                work_channel_type(dest.texture.format).map_err(image_error)?;
                let same_graph =
                    Rc::ptr_eq(&source.texture, &dest.texture) && source.area == dest.area;
                Ok(Self {
                    target: Dest::Graph(Rc::clone(&dest.texture)),
                    area: dest.area.pixels,
                    blend_mode: if same_graph {
                        GraphFilterBltBlendMode::NoBlend
                    } else {
                        blend_mode
                    },
                    same_graph,
                })
            }
            DrawScreen::Back | DrawScreen::Front => {
                let screen = graphics.main.borrow().clone();
                let (width, height) = screen.size();
                Ok(Self {
                    target: Dest::Screen(screen),
                    area: Rect::new(0, 0, width as i32, height as i32),
                    blend_mode,
                    same_graph: false,
                })
            }
        }
    }

    fn size(&self) -> (u32, u32) {
        (self.area.width(), self.area.height())
    }
}

impl GraphFilter {
    /// 大きさが`(width, height)`の画像のうち、フィルターが加工する、左上からの大きさ。
    fn source_size(&self, (width, height): (u32, u32)) -> (u32, u32) {
        match self {
            Self::YuvToRgb {
                right_alpha: true, ..
            } => (width / 2, height),
            _ => (width, height),
        }
    }
}

/// `source`の画素を、`source`の左上が`position`に重なるように写すとき、どちらの画像からもはみ出さない範囲を返す。
/// 値は、読む範囲と、書き込む左上の位置。残る範囲がなければ`None`を返す。
fn clip(
    source: Rect,
    source_size: (u32, u32),
    position: (i32, i32),
    dest_size: (u32, u32),
) -> Option<(Rect, (i32, i32))> {
    let axis = |start: i32, end: i32, size: u32, position: i32, dest_size: u32| {
        let start = i64::from(start);
        let shift = i64::from(position) - start;
        let first = start.max(0).max(-shift);
        let last = i64::from(end)
            .min(i64::from(size))
            .min(i64::from(dest_size) - shift);
        // 画像の内側に収まるので、`i32`で表せる。
        (first < last).then_some((first as i32, last as i32, (first + shift) as i32))
    };
    let (left, right, x) = axis(
        source.left,
        source.right,
        source_size.0,
        position.0,
        dest_size.0,
    )?;
    let (top, bottom, y) = axis(
        source.top,
        source.bottom,
        source_size.1,
        position.1,
        dest_size.1,
    )?;
    Some((Rect::new(left, top, right, bottom), (x, y)))
}

/// キューブマップなら`Error`を返す。
fn check_not_cube_map(name: &'static str, graph: &GraphResource) -> Result<(), Error> {
    if graph.texture.cube_map {
        return Err(CoreError::invalid_argument(name, "キューブマップは使えません").into());
    }
    Ok(())
}

/// `format`の画像に書き込む前の値を入れる、作業用のテクスチャの成分の型。
fn work_channel_type(format: TextureFormat) -> Result<ChannelType, ImageError> {
    match format {
        TextureFormat::Normal(ColorData::Channels(format)) => Ok(format.channel_type()),
        TextureFormat::Normal(_) => Ok(ChannelType::U8),
        TextureFormat::Compressed(_) => Err(ImageError::UnsupportedFormat),
    }
}

impl Graphics {
    /// `source`の`region.source`を`pass`で加工し、`dest`の`region.dest`に書き込む。座標は、それぞれのテクスチャの座標。
    ///
    /// 範囲の条件は、`Batch::copy_with`と同じ。先に`resolve_target`を呼ぶ。
    fn draw_filter(
        &self,
        source: &Rc<GraphTexture>,
        region: Region,
        dest: &Dest,
        pass: &Pass,
        blend_mode: GraphFilterBltBlendMode,
    ) -> Result<(), Error> {
        let dest = match dest {
            Dest::Screen(screen) => {
                self.draw_pass(source, region, screen, pass, blend_mode)?;
                return Ok(());
            }
            Dest::Graph(dest) => dest,
        };
        // Direct3D 11は、同じテクスチャの読み取りと描画を同時にできない。
        let reads_dest = Rc::ptr_eq(source, dest)
            || matches!(&pass.sub_texture, Some(SubTexture::Graph(graph)) if Rc::ptr_eq(graph, dest));
        if let Some(screen) = &dest.screen()?.filter(|_| !reads_dest) {
            self.draw_pass(source, region, screen, pass, blend_mode)?;
            return Ok(());
        }

        let area = region.dest;
        let channel_type = work_channel_type(dest.format).map_err(image_error)?;
        let work = self.filter_work(Work::Dest, area.width(), area.height(), channel_type)?;
        let screen = &(work.screen()?).ok_or(image_error(ImageError::UnsupportedFormat))?;
        if pass.discards || blend_mode == GraphFilterBltBlendMode::Alpha {
            // 書き込まない画素と、混ぜる画素のために、先に元の内容を写す。
            self.blt(dest, area, &work, (0, 0))?;
        }
        let region = Region {
            dest: work.rect(),
            ..region
        };
        self.draw_pass(source, region, screen, pass, blend_mode)?;
        self.blt(&work, work.rect(), dest, (area.left, area.top))
    }

    /// `source`の`region.source`を`pass`で加工し、`screen`の`region.dest`に描く。
    fn draw_pass(
        &self,
        source: &GraphTexture,
        region: Region,
        screen: &Screen,
        pass: &Pass,
        blend_mode: GraphFilterBltBlendMode,
    ) -> Result<(), Error> {
        let blend_mode = match blend_mode {
            GraphFilterBltBlendMode::NoBlend => BlendMode::NoBlend,
            GraphFilterBltBlendMode::Alpha => BlendMode::Alpha,
        };
        let source_view = &source.gpu()?.view;
        let sub_view = match &pass.sub_texture {
            Some(SubTexture::Graph(graph)) => Some(graph.gpu()?.view.clone()),
            Some(SubTexture::Depth(view)) => Some(view.clone()),
            None => None,
        };
        let effect = Effect {
            shader: pass.shader,
            constants: pass.constants,
            sub_textures: [sub_view.as_ref(), None],
            sub_sampler: pass.sub_sampler,
            draw_mode: pass.draw_mode,
            blend: blend_mode.preset().blend,
        };
        let blit = Blit {
            texture: source_view,
            size: (source.width, source.height),
            source: region.source,
            dest: region.dest,
        };
        self.batch.copy_with(&self.device, screen, &blit, &effect)?;
        screen.resolve(&self.device);
        Ok(())
    }

    /// `texture`の全体を、8画素の範囲でぼかす。`param`は、`GraphFilter::Gauss`のものと同じ。
    ///
    /// 先に`resolve_target`を呼ぶ。
    pub(super) fn blur(&self, texture: &Rc<GraphTexture>, param: u32) -> Result<(), Error> {
        let rect = texture.rect();
        let source = spatial::Source {
            texture,
            area: rect,
        };
        self.draw_spatial(
            &spatial::Filter::gauss(GaussPixelWidth::Pixel8, param),
            &source,
            Region::same_size(rect, (0, 0)),
            &Dest::Graph(Rc::clone(texture)),
            None,
            GraphFilterBltBlendMode::NoBlend,
        )
    }

    /// 4つの成分が`channel_type`の、`work`のための描画先を返す。内容は決まっていない。
    ///
    /// 前に同じ`work`で返したテクスチャを、使い終わってから呼ぶ。
    fn filter_work(
        &self,
        work: Work,
        width: u32,
        height: u32,
        channel_type: ChannelType,
    ) -> Result<Rc<GraphTexture>, Error> {
        let channel_format = ChannelFormat::new(4, channel_type).map_err(image_error)?;
        let options = GraphOptions {
            draw_valid: Some(ScreenOptions {
                alpha_channel: true,
                channel_format,
                z_buffer: None,
                ..Default::default()
            }),
            ..Default::default()
        };
        let cache = &mut self.filter_works.borrow_mut()[work as usize];
        if let Some(work) = cache
            && (work.width, work.height) == (width, height)
            && work.format == TextureFormat::Normal(channel_format.into())
        {
            return Ok(Rc::clone(work));
        }
        // 新しいものを作る前に、前のものを手放す。
        cache.take();
        let work = Rc::new(GraphTexture::empty(self, width, height, &options)?);
        *cache = Some(Rc::clone(&work));
        Ok(work)
    }
}

/// フィルターの関数です。
///
/// 描画を使わない設定では、[`GraphicsError::Disabled`](crate::GraphicsError::Disabled)を返します。
impl Dx {
    /// 画像の全体にフィルターを掛けます。`GraphFilter`に当たります。
    ///
    /// `graph`の複製と、同じテクスチャを使う画像の重なる部分も変わります。先に描いた内容は変わりません。
    /// ほかの動作とエラーは、[`Dx::graph_filter_rect_blt`]と同じです。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, screen: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::{GraphFilter, HueType};
    ///
    /// let filter = GraphFilter::Hsb {
    ///     hue: HueType::Relative(30),
    ///     saturation: 40,
    ///     bright: 0,
    ///     premul_alpha: false,
    /// };
    /// dx.graph_filter(screen, &filter)?;
    /// # Ok(())
    /// # }
    /// ```
    #[doc(alias = "GraphFilter")]
    pub fn graph_filter(&self, graph: &Graph, filter: &GraphFilter) -> Result<(), Error> {
        self.graph_filter_blt(graph, graph, filter)
    }

    /// `source`の全体にフィルターを掛けた結果を、`dest`の左上に書き込みます。`GraphFilterBlt`に当たります。
    ///
    /// 動作とエラーは、[`Dx::graph_filter_rect_blt`]と同じです。
    #[doc(alias = "GraphFilterBlt")]
    pub fn graph_filter_blt(
        &self,
        source: &Graph,
        dest: impl Into<DrawScreen>,
        filter: &GraphFilter,
    ) -> Result<(), Error> {
        let inner = self.enter();
        inner.graphics.get()?;
        let (width, height) = source.get(inner)?.size();
        let rect = Rect::new(0, 0, width as i32, height as i32);
        self.graph_filter_rect_blt(source, rect, dest, 0, 0, filter)
    }

    /// `source`の`rect`にフィルターを掛けた結果を、`dest`の左上が`(dest_x, dest_y)`の範囲に書き込みます。
    /// `GraphFilterRectBlt`に当たります。
    ///
    /// `dest`には、画像か[`DrawScreen::Back`]を渡します。[`DrawScreen::Front`]は、[`DrawScreen::Back`]と同じです。
    /// 拡大か縮小をするフィルターでは、結果の左上が`(dest_x, dest_y)`になります。
    /// どちらの画像からはみ出す部分も無視します。残る部分がなければ、何もしません。
    ///
    /// 周りの画素を使うフィルターは、`rect`の外側でも、`source`の内側なら使います。そのため結果は、
    /// `source`の全体に掛けた結果の一部と同じになります。`source`の外側は、最も近い端の画素とみなします。
    ///
    /// 結果は、色もアルファも置き換えます。書き込み先と混ぜるには、[`Dx::set_graph_filter_blt_blend_mode`]を使います。
    /// 描く範囲や輝度などの、描画の設定は使いません。`dest`にミップマップがあれば、作り直します。
    /// ただし、小さいミップマップを描画先にした画像では変わりません([`ScreenOptions::mip_levels`](crate::ScreenOptions::mip_levels))。
    ///
    /// `source`と`dest`は、同じ画像でも、現在の描画先でもかまいません。
    /// 描画先にできない画像でもかまいませんが、`dest`がそうであれば、GPUの処理が終わるのを待つため、時間がかかります。
    /// また、8ビットより粗い形式では、表せない細かさの値を切り捨てます。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, photo: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::{DrawScreen, GraphFilter, Rect};
    ///
    /// // 左上の64×64画素を反転して、裏画面の(100, 50)に書き込む。
    /// let filter = GraphFilter::Invert { premul_alpha: false };
    /// dx.graph_filter_rect_blt(photo, Rect::new(0, 0, 64, 64), DrawScreen::Back, 100, 50, &filter)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 引数の誤りでは、画像は変わりません。書き込む部分がなくても、引数は確かめます。
    ///
    /// - `filter`の引数が、説明した範囲にないとき: [`CoreError::InvalidArgument`]
    /// - [`GraphFilter::Ssao`]で、現在のカメラの設定ではZバッファの値から位置を求められないとき: [`CoreError::InvalidArgument`]
    /// - デバイスの機能レベルが、`filter`の説明にあるものより低いとき:
    ///   [`GraphicsError::UnsupportedFeatureLevel`](crate::GraphicsError::UnsupportedFeatureLevel)
    /// - 渡した画像がキューブマップのときと、`dest`がほかの面か小さいミップマップのとき: [`CoreError::InvalidArgument`]
    /// - `rect`が空のとき: [`ImageError::InvalidRect`]
    /// - `dest`が圧縮形式のときと、`source`か`dest`の形式の計算にデバイスが対応していないとき: [`ImageError::UnsupportedFormat`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    /// - 先に呼んだ描画と、フィルターの描画に失敗したとき: [`Error::Graphics`]
    #[doc(alias = "GraphFilterRectBlt")]
    pub fn graph_filter_rect_blt(
        &self,
        source: &Graph,
        rect: Rect,
        dest: impl Into<DrawScreen>,
        dest_x: i32,
        dest_y: i32,
        filter: &GraphFilter,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        let source = source.get(inner)?;
        check_not_cube_map("source", source)?;
        let dest = FilterDest::new(inner, &graphics, source, dest.into())?;
        let plan = match color::pass(filter, inner, source)? {
            Some(pass) => Plan::Color(Box::new(pass)),
            None => Plan::Spatial(spatial::filter(filter, inner, &graphics, source)?),
        };
        if rect.is_empty() {
            return Err(image_error(ImageError::InvalidRect(rect)));
        }
        let (source_size, dest_size) = (source.size(), dest.size());
        let position = (dest_x, dest_y);
        let region = match &plan {
            Plan::Color(_) => clip(rect, filter.source_size(source_size), position, dest_size)
                .map(|(rect, position)| Region::same_size(rect, position)),
            Plan::Spatial(filter) => filter.region(rect, source_size, position, dest_size),
        };
        let Some(region) = region else {
            return Ok(());
        };
        graphics.resolve_target()?;
        // それぞれのテクスチャの座標に直す。
        let source_area = source.area.pixels;
        let region = region.offset(source_area, dest.area);
        match &plan {
            Plan::Color(pass) => {
                graphics.draw_filter(&source.texture, region, &dest.target, pass, dest.blend_mode)
            }
            Plan::Spatial(filter) => {
                let rect = clip(rect, source_size, (rect.left, rect.top), source_size)
                    .map(|(rect, _)| offset(rect, source_area.left, source_area.top))
                    .filter(|_| dest.same_graph);
                let source = spatial::Source {
                    texture: &source.texture,
                    area: source_area,
                };
                graphics.draw_spatial(filter, &source, region, &dest.target, rect, dest.blend_mode)
            }
        }
    }

    /// フィルターと合成の結果を書き込む方法を設定します。`SetGraphFilterBltBlendMode`に当たります。
    ///
    /// [`Dx::graph_filter_blt`]、[`Dx::graph_filter_rect_blt`]、[`Dx::graph_blend_blt`]、[`Dx::graph_blend_rect_blt`]、
    /// [`Dx::graph_blend_rect_blt2`]で使います。
    /// 既定値は[`GraphFilterBltBlendMode::NoBlend`]です。
    /// 元の画像と書き込み先が同じ画像なら、この設定によらず、混ぜずに置き換えます。
    pub fn set_graph_filter_blt_blend_mode(&self, blend_mode: GraphFilterBltBlendMode) {
        self.enter().graphics.filter_blend_mode.set(blend_mode);
    }

    /// [`Dx::set_graph_filter_blt_blend_mode`]の設定を返します。
    pub fn graph_filter_blt_blend_mode(&self) -> GraphFilterBltBlendMode {
        self.enter().graphics.filter_blend_mode.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 写す範囲は両方の画像の内側に収まる() {
        let clip = |rect: [i32; 4], position| {
            let [left, top, right, bottom] = rect;
            clip(
                Rect::new(left, top, right, bottom),
                (10, 20),
                position,
                (30, 15),
            )
            .map(|(rect, position)| ([rect.left, rect.top, rect.right, rect.bottom], position))
        };
        // はみ出さない。
        assert_eq!(clip([1, 2, 5, 7], (3, 4)), Some(([1, 2, 5, 7], (3, 4))));
        assert_eq!(
            clip([0, 0, 10, 15], (20, 0)),
            Some(([0, 0, 10, 15], (20, 0)))
        );
        // 元の画像からはみ出す。
        assert_eq!(clip([-2, -3, 11, 4], (5, 6)), Some(([0, 0, 10, 4], (7, 9))));
        assert_eq!(
            clip([8, 18, 12, 25], (0, 0)),
            Some(([8, 18, 10, 20], (0, 0)))
        );
        // 書き込み先からはみ出す。
        assert_eq!(clip([1, 2, 9, 12], (-3, -4)), Some(([4, 6, 9, 12], (0, 0))));
        assert_eq!(
            clip([1, 2, 9, 12], (26, 11)),
            Some(([1, 2, 5, 6], (26, 11)))
        );
        // 両方からはみ出す。左は、大きいほうに合わせる。
        assert_eq!(clip([-2, -6, 5, 5], (-5, -4)), Some(([3, 0, 5, 5], (0, 2))));
        // 残らない。
        for (rect, position) in [
            ([10, 0, 12, 5], (0, 0)),
            ([0, 20, 5, 22], (0, 0)),
            ([-4, 0, 0, 5], (0, 0)),
            ([0, -4, 5, 0], (0, 0)),
            ([0, 0, 5, 5], (30, 0)),
            ([0, 0, 5, 5], (0, 15)),
            ([0, 0, 5, 5], (-5, 0)),
            ([0, 0, 5, 5], (0, -5)),
        ] {
            assert_eq!(clip(rect, position), None, "{rect:?} {position:?}");
        }
        // 端の値でもあふれない。
        let (min, max) = (i32::MIN, i32::MAX);
        assert_eq!(clip([min, min, max, max], (max, max)), None);
        assert_eq!(clip([max - 1, 0, max, 5], (min, 0)), None);
        assert_eq!(
            clip([min, min, max, max], (min, min)),
            Some(([0, 0, 10, 15], (0, 0)))
        );
    }
}
