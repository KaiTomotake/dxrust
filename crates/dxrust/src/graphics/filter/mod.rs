//! 画像のフィルター。
//!
//! 種類と引数は`GraphFilter`にまとめる。種類ごとの計算は、`Pass`にして`Graphics::draw_filter`に渡す。
//! 書き込み先への直接の描画と、作業用のテクスチャの使い分けは、`Graphics::draw_filter`が行う。

mod color;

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

#[cfg(feature = "testing")]
pub(super) use self::color::shaders;
use super::{
    Graphics,
    batch::{Effect, EffectConstants},
    blend::BlendMode,
    graph::{Graph, GraphResource, GraphTexture, image_error},
    graph_options::GraphOptions,
    render_target::{DrawScreen, ScreenOptions},
    screen::Screen,
    shader::EffectShader,
};
use crate::{Dx, Error, Rect};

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

/// [`Dx::graph_filter_blt`]と[`Dx::graph_filter_rect_blt`]が、フィルターの結果を書き込む方法です。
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

/// 1回の描画で行うフィルターの計算。
struct Pass {
    shader: EffectShader,
    constants: EffectConstants,
    /// 2つ目に読む画像。
    sub_graph: Option<Rc<GraphTexture>>,
    /// 書き込まない画素があるか。
    discards: bool,
}

/// フィルターの結果を書き込む先。
enum Dest {
    /// 裏画面。
    Screen(Screen),
    Graph(Rc<GraphTexture>),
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
    /// `source`の`rect`を`pass`で加工し、`dest`の`(x, y)`に書き込む。座標はテクスチャの座標で、どちらからもはみ出してはならない。
    ///
    /// 先に`resolve_target`を呼ぶ。
    fn draw_filter(
        &self,
        source: &Rc<GraphTexture>,
        rect: Rect,
        dest: &Dest,
        (x, y): (i32, i32),
        pass: &Pass,
        blend_mode: GraphFilterBltBlendMode,
    ) -> Result<(), Error> {
        let dest = match dest {
            Dest::Screen(screen) => {
                self.draw_pass(source, rect, screen, (x, y), pass, blend_mode)?;
                return Ok(());
            }
            Dest::Graph(dest) => dest,
        };
        // Direct3D 11は、同じテクスチャの読み取りと描画を同時にできない。
        let reads_dest = [Some(source), pass.sub_graph.as_ref()]
            .into_iter()
            .flatten()
            .any(|texture| Rc::ptr_eq(texture, dest));
        if let Some(screen) = dest.screen.as_ref().filter(|_| !reads_dest) {
            self.draw_pass(source, rect, screen, (x, y), pass, blend_mode)?;
            return Ok(());
        }

        let (width, height) = (rect.width(), rect.height());
        let work = self.filter_work(width, height, dest.format)?;
        let screen = work
            .screen
            .as_ref()
            .ok_or(image_error(ImageError::UnsupportedFormat))?;
        if pass.discards || blend_mode == GraphFilterBltBlendMode::Alpha {
            // 書き込まない画素と、混ぜる画素のために、先に元の内容を写す。
            let area = Rect::new(x, y, x + width as i32, y + height as i32);
            self.blt(dest, area, &work, (0, 0))?;
        }
        self.draw_pass(source, rect, screen, (0, 0), pass, blend_mode)?;
        self.blt(&work, work.rect(), dest, (x, y))
    }

    /// `source`の`rect`を`pass`で加工し、`screen`の`position`に描く。
    fn draw_pass(
        &self,
        source: &GraphTexture,
        rect: Rect,
        screen: &Screen,
        position: (i32, i32),
        pass: &Pass,
        blend_mode: GraphFilterBltBlendMode,
    ) -> Result<(), Error> {
        let blend_mode = match blend_mode {
            GraphFilterBltBlendMode::NoBlend => BlendMode::NoBlend,
            GraphFilterBltBlendMode::Alpha => BlendMode::Alpha,
        };
        let effect = Effect {
            shader: pass.shader,
            constants: pass.constants,
            sub_texture: pass.sub_graph.as_ref().map(|graph| &graph.view),
            blend: blend_mode.preset().blend,
        };
        self.batch.copy_with(
            &self.device,
            screen,
            position,
            &source.view,
            (source.width, source.height),
            rect,
            Some(&effect),
        )?;
        screen.resolve(&self.device);
        Ok(())
    }

    /// `format`の画像に書き込む前の値を入れる、作業用の描画先を返す。内容は決まっていない。
    fn filter_work(
        &self,
        width: u32,
        height: u32,
        format: TextureFormat,
    ) -> Result<Rc<GraphTexture>, Error> {
        let channel_type = work_channel_type(format).map_err(image_error)?;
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
        let mut cache = self.filter_work.borrow_mut();
        if let Some(work) = &*cache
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
    /// どちらの画像からはみ出す部分も無視します。残る部分がなければ、何もしません。
    ///
    /// 結果は、色もアルファも置き換えます。書き込み先と混ぜるには、[`Dx::set_graph_filter_blt_blend_mode`]を使います。
    /// 描く範囲や輝度などの、描画の設定は使いません。`dest`にミップマップがあれば、作り直します。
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
    /// どの場合も、画像は変わりません。書き込む部分がなくても、引数は確かめます。
    ///
    /// - `filter`の引数が、説明した範囲にないとき: [`CoreError::InvalidArgument`]
    /// - 渡した画像がキューブマップのときと、`dest`がほかの面か小さいミップマップのとき: [`CoreError::InvalidArgument`]
    /// - `rect`が空のとき: [`ImageError::InvalidRect`]
    /// - `dest`が圧縮形式のときと、`dest`の形式の計算にデバイスが対応していないとき: [`ImageError::UnsupportedFormat`]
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
        let mut blend_mode = inner.graphics.filter_blend_mode.get();
        let (dest, dest_area) = match dest.into().normalized() {
            DrawScreen::GraphSurface(_) => {
                let reason = "最初の面の、最も大きいミップマップのほかは指定できません";
                return Err(CoreError::invalid_argument("dest", reason).into());
            }
            DrawScreen::Graph(dest) => {
                let dest = dest.get(inner)?;
                check_not_cube_map("dest", dest)?;
                work_channel_type(dest.texture.format).map_err(image_error)?;
                if Rc::ptr_eq(&source.texture, &dest.texture) && source.area == dest.area {
                    blend_mode = GraphFilterBltBlendMode::NoBlend;
                }
                (Dest::Graph(Rc::clone(&dest.texture)), dest.area.pixels)
            }
            DrawScreen::Back | DrawScreen::Front => {
                let screen = graphics.main.borrow().clone();
                let (width, height) = screen.size();
                let area = Rect::new(0, 0, width as i32, height as i32);
                (Dest::Screen(screen), area)
            }
        };
        let pass = color::pass(filter, inner, source)?;
        if rect.is_empty() {
            return Err(image_error(ImageError::InvalidRect(rect)));
        }
        let Some((rect, (x, y))) = clip(
            rect,
            filter.source_size(source.size()),
            (dest_x, dest_y),
            (dest_area.width(), dest_area.height()),
        ) else {
            return Ok(());
        };
        graphics.resolve_target()?;
        // それぞれのテクスチャの座標に直す。
        let source_area = source.area.pixels;
        let rect = Rect::new(
            source_area.left + rect.left,
            source_area.top + rect.top,
            source_area.left + rect.right,
            source_area.top + rect.bottom,
        );
        let position = (dest_area.left + x, dest_area.top + y);
        graphics.draw_filter(&source.texture, rect, &dest, position, &pass, blend_mode)
    }

    /// [`Dx::graph_filter_blt`]と[`Dx::graph_filter_rect_blt`]の結果を書き込む方法を設定します。
    /// `SetGraphFilterBltBlendMode`に当たります。
    ///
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
