//! 文字列の描画。

use std::{
    fmt::{self, Write as _},
    rc::Rc,
};

use dxrust_core::ColorU8;

use super::{
    ArrangeOptions,
    CharShape,
    Font,
    FontDrawType,
    FontResource,
    FontType,
    PlacedChar,
    cache::Glyph,
    placement::{Placement, Point},
};
use crate::{
    CoreError,
    Dx,
    Error,
    WriteZMode,
    app::Inner,
    graphics::{Corner, DrawSetting, Graphics, Transparency},
};

/// 文字列の色です。
///
/// 色のアルファは、文字の不透明度になります。[`Dx::set_draw_blend_mode`]の`param`と掛け合わせます。
///
/// 文字列を描く関数には、次のどれかを渡します。
///
/// - 本体の色の[`ColorU8`]。縁は黒になります。
/// - 本体と縁の色の組の`(ColorU8, ColorU8)`。
/// - `StringColor`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StringColor {
    /// 本体の色。
    pub body: ColorU8,
    /// 縁の色。縁のないフォントでは使いません。
    #[doc(alias = "EdgeColor")]
    pub edge: ColorU8,
}

impl From<ColorU8> for StringColor {
    fn from(body: ColorU8) -> Self {
        Self {
            body,
            edge: ColorU8::new(0, 0, 0, 255),
        }
    }
}

impl From<(ColorU8, ColorU8)> for StringColor {
    fn from((body, edge): (ColorU8, ColorU8)) -> Self {
        Self { body, edge }
    }
}

/// [`Dx::draw_rota_string`]などでの、文字列の置き方です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotaStringOptions {
    /// 横と縦の拡大率。既定値はどちらも1です。縦書きでも、描いた文字列の横と縦の倍率です。
    #[doc(alias = "ExRateX")]
    #[doc(alias = "ExRateY")]
    pub ex_rate: (f64, f64),
    /// 回転と拡大の中心。拡大する前の文字列の左上から、右と下への距離で表します。既定値は左上の`(0.0, 0.0)`です。
    ///
    /// 縦書きでは、横書きにしたときの位置で表します。1番目が下へ、2番目が左への距離になります。
    #[doc(alias = "RotCenterX")]
    #[doc(alias = "RotCenterY")]
    pub rot_center: (f64, f64),
    /// 時計回りに回す角度。単位はラジアンで、既定値は0です。
    #[doc(alias = "RotAngle")]
    pub rot_angle: f64,
    /// 縦書きにするか。既定値は`false`です。
    #[doc(alias = "VerticalFlag")]
    pub vertical: bool,
}

impl Default for RotaStringOptions {
    fn default() -> Self {
        Self {
            ex_rate: (1.0, 1.0),
            rot_center: (0.0, 0.0),
            rot_angle: 0.0,
            vertical: false,
        }
    }
}

/// 文字列の置き方。
enum Arrangement {
    Extend {
        origin: Point,
        ex_rate: (f64, f64),
        vertical: bool,
    },
    Rota {
        origin: Point,
        options: RotaStringOptions,
    },
    Modi {
        points: [Point; 4],
        vertical: bool,
    },
}

impl Arrangement {
    fn normal<T: Into<f64>>(x: T, y: T, vertical: bool) -> Self {
        Self::extend(x, y, (1.0, 1.0), vertical)
    }

    fn extend<T: Into<f64>>(x: T, y: T, ex_rate: (f64, f64), vertical: bool) -> Self {
        Self::Extend {
            origin: [x.into(), y.into()],
            ex_rate,
            vertical,
        }
    }

    fn rota<T: Into<f64>>(x: T, y: T, options: &RotaStringOptions) -> Self {
        Self::Rota {
            origin: [x.into(), y.into()],
            options: *options,
        }
    }

    fn modi<T: Into<f64>>(points: [(T, T); 4], vertical: bool) -> Self {
        Self::Modi {
            points: points.map(|(x, y)| [x.into(), y.into()]),
            vertical,
        }
    }

    fn validate(&self) -> Result<(), CoreError> {
        let check = |name, values: &[f64]| {
            if values.iter().all(|value| value.is_finite()) {
                Ok(())
            } else {
                Err(CoreError::invalid_argument(name, "有限の値にしてください"))
            }
        };
        match self {
            Self::Extend {
                origin, ex_rate, ..
            } => {
                check("x, y", origin)?;
                check("ex_rate", &<[f64; 2]>::from(*ex_rate))
            }
            Self::Rota { origin, options } => {
                check("x, y", origin)?;
                check("ex_rate", &<[f64; 2]>::from(options.ex_rate))?;
                check("rot_center", &<[f64; 2]>::from(options.rot_center))?;
                check("rot_angle", &[options.rot_angle])
            }
            Self::Modi { points, .. } => check("points", points.as_flattened()),
        }
    }
}

/// 字形を描くために集めたもの。
struct Painter<'a> {
    graphics: &'a Rc<Graphics>,
    setting: &'a DrawSetting,
    color: StringColor,
    draw_type: FontDrawType,
    /// 画素の境目に合わせて、等倍で描くか。
    integer: bool,
    /// 画像を描く座標が整数か。拡大しても変わらない。
    image_integer: bool,
}

impl Painter<'_> {
    /// 文字の本体と縁のうち、`draw_type`にあるものを描く。
    fn draw(
        &self,
        placement: &Placement,
        draw_type: FontDrawType,
        placed: &PlacedChar<'_>,
    ) -> Result<(), Error> {
        match placed.shape {
            CharShape::Glyph(glyph) => self.draw_glyph(placement, draw_type, placed, glyph),
            CharShape::Image(_) if draw_type == FontDrawType::EdgeOnly => Ok(()),
            CharShape::Image(image) => {
                let (left, top) = (placed.x as f64, placed.y as f64);
                let (width, height) = placed.shape.size();
                let rect = [left, top, left + f64::from(width), top + f64::from(height)];
                let quads = placement.quads(rect).into_iter().map(|quad| {
                    quad.map(|corner| {
                        let [x, y] = corner.local;
                        (corner.screen, [x - left, y - top])
                    })
                });
                self.graphics.draw_font_image(
                    &image.graph,
                    self.setting,
                    self.image_integer,
                    self.color.body,
                    quads,
                )
            }
        }
    }

    fn draw_glyph(
        &self,
        placement: &Placement,
        draw_type: FontDrawType,
        placed: &PlacedChar<'_>,
        glyph: &Glyph,
    ) -> Result<(), Error> {
        let Some(body) = &glyph.body else {
            return Ok(());
        };
        let font = placed.font;
        let premul_alpha = font.options.premul_alpha;
        let (texture, slot) =
            font.atlas
                .borrow_mut()
                .slot(self.graphics, glyph, body, premul_alpha)?;
        // 拡大や回転をするときは、周りの透明な画素も描いて、補間した縁を滑らかにする。
        let margin = if self.integer { 0.0 } else { 1.0 };
        let (left, top) = (placed.x as f64, placed.y as f64);
        let (right, bottom) = (
            left + f64::from(body.width()),
            top + f64::from(body.height()),
        );
        let quads = placement.quads([left - margin, top - margin, right + margin, bottom + margin]);
        let (width, height) = texture.size();

        let edge = glyph.edge.as_ref().map(|_| (slot.edge, self.color.edge));
        let parts = [
            edge.filter(|_| draw_type != FontDrawType::BodyOnly),
            (draw_type != FontDrawType::EdgeOnly).then_some((slot.body, self.color.body)),
        ];
        for ((slot_x, slot_y), color) in parts.into_iter().flatten() {
            let transparency = match font.options.font_type {
                // 不透明な色では、原典と同じく、混ぜずに書き込む。
                FontType::Normal if color.a == 255 => Transparency::AlphaTest,
                _ => Transparency::AlphaChannel,
            };
            let state = self
                .setting
                .glyph_state(transparency, self.integer, premul_alpha);
            let color = self.setting.shape_color(color);
            for quad in &quads {
                let corners = quad.map(|corner| Corner {
                    position: corner.screen.map(|value| value as f32),
                    uv: [
                        ((f64::from(slot_x) + corner.local[0] - left) / f64::from(width)) as f32,
                        ((f64::from(slot_y) + corner.local[1] - top) / f64::from(height)) as f32,
                    ],
                });
                // `f32`で表せないほど遠い位置では、何も映らない。
                if corners
                    .iter()
                    .all(|corner| corner.position.iter().all(|value| value.is_finite()))
                {
                    self.graphics.draw_glyph(&state, &texture, corners, color)?;
                }
            }
        }
        Ok(())
    }
}

impl FontResource {
    /// 縦書きの最初の行の右端のX座標。
    fn line_right(&self) -> f64 {
        // 大きさの補正で増えた高さは、左右に半分ずつ、行の外に出す。
        f64::from(self.height - self.line_shift() * 2)
    }

    /// 自由変形で、四角形に合わせる範囲。左、上、右、下の順。
    fn modi_area(
        &self,
        text: &str,
        line_right: Option<f64>,
        options: ArrangeOptions,
    ) -> Result<[f64; 4], Error> {
        // 行の座標での、文字の並ぶ向きと、行の並ぶ向きの範囲。
        let mut length = 0;
        let (mut top, mut bottom) = (i64::MAX, 0);
        // 見える文字がある行のうち、最も下の行の位置。
        let mut last_line = 0;
        self.layout(text, false, options, |placed| {
            let (width, height) = placed.shape.size();
            length = length.max(placed.x + i64::from(width));
            if width > 0 {
                top = top.min(placed.y);
                bottom = bottom.max(placed.y + i64::from(height));
                last_line = last_line.max(placed.line);
            }
            Ok(())
        })?;
        Ok(match line_right {
            None => [0.0, 0.0, length as f64, bottom as f64],
            // 見える文字がなければ、`right`は負の値になる。
            Some(right) => [-last_line as f64, 0.0, right - top as f64, length as f64],
        })
    }
}

/// 描くものと、描き方。
struct DrawString<'a> {
    text: &'a str,
    color: StringColor,
    arrangement: Arrangement,
    /// `integer`は、座標が整数か。
    integer: bool,
    setting: DrawSetting,
    draw_type: FontDrawType,
    ignore_lf: bool,
}

impl DrawString<'_> {
    fn draw(&self, inner: &Inner, font: &Font) -> Result<(), Error> {
        self.arrangement.validate()?;
        let font = font.get(inner)?;
        let options = ArrangeOptions {
            ignore_lf: self.ignore_lf,
            uses_images: true,
        };
        let graphics = inner.graphics.get()?;
        let right = |vertical: bool| vertical.then(|| font.line_right());
        let placement = match &self.arrangement {
            Arrangement::Extend {
                origin,
                ex_rate,
                vertical,
            } => Placement::extend(right(*vertical), *origin, (*ex_rate).into()),
            Arrangement::Rota { origin, options } => Placement::rotate(
                right(options.vertical),
                *origin,
                options.ex_rate.into(),
                options.rot_center.into(),
                options.rot_angle,
            ),
            Arrangement::Modi { points, vertical } => {
                let right = right(*vertical);
                let area = font.modi_area(self.text, right, options)?;
                Placement::quad(right, *points, area)
            }
        };
        let is_transformed = self.setting.is_transformed_2d();
        let painter = Painter {
            graphics: &graphics,
            setting: &self.setting,
            color: self.color,
            draw_type: self.draw_type,
            integer: self.integer
                && !is_transformed
                && matches!(
                    self.arrangement,
                    Arrangement::Extend {
                        ex_rate: (1.0, 1.0),
                        ..
                    }
                ),
            image_integer: self.integer
                && !is_transformed
                && matches!(self.arrangement, Arrangement::Extend { .. }),
        };
        let draw = |draw_type| {
            font.layout(self.text, false, options, |placed| {
                painter.draw(&placement, draw_type, &placed)
            })?;
            Ok(())
        };
        match (&self.arrangement, painter.draw_type) {
            // 自由変形では、すべての縁の上に、すべての本体を重ねる。
            (Arrangement::Modi { .. }, FontDrawType::Both) => {
                if font.may_have_edge() {
                    draw(FontDrawType::EdgeOnly)?;
                }
                draw(FontDrawType::BodyOnly)
            }
            (_, draw_type) => draw(draw_type),
        }
    }
}

impl Inner {
    /// 利用者の描画の設定によらずに、文字列を等倍の横書きで描く。
    pub(crate) fn draw_plain_string(
        &self,
        (x, y): (i64, i64),
        text: &str,
        color: StringColor,
        font: &Font,
    ) -> Result<(), Error> {
        DrawString {
            text,
            color,
            arrangement: Arrangement::normal(x as f64, y as f64, false),
            integer: true,
            setting: DrawSetting::default(),
            draw_type: FontDrawType::Both,
            ignore_lf: true,
        }
        .draw(self, font)
    }
}

/// `text`を文字列にする。
pub(crate) fn to_text(text: impl fmt::Display) -> Result<String, Error> {
    let mut string = String::new();
    write!(string, "{text}")
        .map_err(|_| CoreError::invalid_argument("text", "文字列に変換できません"))?;
    Ok(string)
}

/// 整数を、`radix`進数の文字列にする。原典の`_itow_s`と同じく、10進数以外では、負の値を2の補数で表す。
fn integer_text(num: i32, radix: u32) -> Result<String, Error> {
    if !(2..=36).contains(&radix) {
        return Err(CoreError::invalid_argument("radix", "2から36までにしてください").into());
    }
    if radix == 10 {
        return Ok(num.to_string());
    }
    let mut rest = num.cast_unsigned();
    let mut digits = Vec::new();
    loop {
        digits.extend(char::from_digit(rest % radix, radix));
        rest /= radix;
        if rest == 0 {
            return Ok(digits.into_iter().rev().collect());
        }
    }
}

fn float_text(num: f64, length: u8) -> String {
    format!("{num:.*}", usize::from(length))
}

impl Dx {
    /// 利用者の描画の設定で描く。`write_z_mode`があれば、色の代わりにZ値を書き込む。
    fn draw_arranged(
        &self,
        arrangement: Arrangement,
        integer: bool,
        text: impl fmt::Display,
        color: StringColor,
        font: &Font,
        write_z_mode: Option<WriteZMode>,
    ) -> Result<(), Error> {
        self.enter();
        // 文字列への変換は、利用者の処理を呼ぶ。その中で変えた設定も、描画に使う。
        let text = to_text(text)?;
        let inner = self.enter();
        let setting = inner.graphics.draw_setting();
        DrawString {
            text: &text,
            color,
            arrangement,
            integer,
            setting: match write_z_mode {
                Some(mode) => setting.to_z_buffer(mode),
                None => setting,
            },
            draw_type: inner.font.only_draw_type(),
            ignore_lf: inner.font.ignore_lf(),
        }
        .draw(inner, font)
    }
}

/// 文字列を描く関数です。
///
/// 名前に`to_handle`の付かない関数は、既定のフォント([`Dx::default_font_handle`])を使います。
///
/// 色を混ぜる方法([`Dx::set_draw_blend_mode`])や、輝度([`Dx::set_draw_bright`])などの設定を使います。
/// [`BlendMode::NoBlend`](crate::BlendMode::NoBlend)でも、文字の縁の濃さと、色のアルファは、不透明度として使います。
/// 色を反転するブレンドモードでは、文字の色を反転します。
/// 乗算済みアルファのフォント([`FontOptions::premul_alpha`](crate::FontOptions::premul_alpha))には、`Pma`で始まるブレンドモードを使ってください。
impl Dx {
    /// 横書きの文字列を、左上が`(x, y)`になるように描きます。`DrawString`に当たります。
    ///
    /// `text`には、`&str`のほかに、`format_args!`の値や、数値などの[`Display`](fmt::Display)を実装した値を渡せます。
    ///
    /// 改行(`\n`)で、次の行に進みます。空白や、画像のない文字は、幅の分だけ進みます。
    /// 縁のあるフォントでは、文字ごとに、縁、本体の順に重ねます。
    /// [`Dx::set_font_only_draw_type`]で、片方だけを描けます。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, score: u32) -> Result<(), dxrust::Error> {
    /// use dxrust::get_color;
    ///
    /// let (white, red) = (get_color(255, 255, 255), get_color(255, 0, 0));
    /// dx.draw_string(10, 10, "こんにちは", white)?;
    /// // 縁の色も指定する。
    /// dx.draw_string(10, 40, format_args!("得点: {score:05}"), (white, red))?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawNString")]
    #[doc(alias = "DrawFormatString")]
    #[doc(alias = "DrawFormatString2")]
    pub fn draw_string(
        &self,
        x: i32,
        y: i32,
        text: impl fmt::Display,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_string_to_handle(x, y, text, color, &font)
    }

    /// `font`を使って、[`Dx::draw_string`]と同じことをします。`DrawStringToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// 字形とメモリのエラーでは、それより前の文字は描いたものとして扱います。
    ///
    /// - 座標、拡大率、回転の中心、角度に、無限大か非数があるとき: [`CoreError::InvalidArgument`]
    /// - `text`の[`Display`](fmt::Display)が失敗を返したとき: [`CoreError::InvalidArgument`]
    /// - 字形を得られないとき: [`FontError::Glyph`](crate::FontError::Glyph)。フォントデータファイルに字形がないときは[`FontError::GlyphNotFound`](crate::FontError::GlyphNotFound)
    /// - 字形が、デバイスの扱えるテクスチャより大きいとき: [`ImageError::InvalidSize`](crate::ImageError::InvalidSize)
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`](crate::ImageError::OutOfMemory)
    /// - 終了した[`Dx`]か別の[`Dx`]で作ったフォントのとき: [`Error::HandleOwnerMismatch`]
    /// - 文字の代わりに登録した画像が、現在の描画先のとき: [`GraphicsError::DrawScreenInUse`](crate::GraphicsError::DrawScreenInUse)
    /// - 描画を使わない設定のときと、描画の資源を作れないとき: [`Error::Graphics`]
    ///
    /// 描画はまとめて行うため、先に呼んだ描画の失敗を返すことがあります。
    #[doc(alias = "DrawNStringToHandle")]
    #[doc(alias = "DrawFormatStringToHandle")]
    #[doc(alias = "DrawFormatString2ToHandle")]
    pub fn draw_string_to_handle(
        &self,
        x: i32,
        y: i32,
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::normal(x, y, false);
        self.draw_arranged(arrangement, true, text, color.into(), font, None)
    }

    /// 小数の座標で、[`Dx::draw_string`]と同じことをします。`DrawStringF`に当たります。
    ///
    /// [`Dx::set_draw_mode`]で[`DrawMode::Bilinear`](crate::DrawMode::Bilinear)を設定すると、1画素より細かく動かせます。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawNStringF")]
    #[doc(alias = "DrawFormatStringF")]
    #[doc(alias = "DrawFormatString2F")]
    pub fn draw_string_f(
        &self,
        x: f32,
        y: f32,
        text: impl fmt::Display,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_string_f_to_handle(x, y, text, color, &font)
    }

    /// `font`を使って、[`Dx::draw_string_f`]と同じことをします。`DrawStringFToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawNStringFToHandle")]
    #[doc(alias = "DrawFormatStringFToHandle")]
    #[doc(alias = "DrawFormatString2FToHandle")]
    pub fn draw_string_f_to_handle(
        &self,
        x: f32,
        y: f32,
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::normal(x, y, false);
        self.draw_arranged(arrangement, false, text, color.into(), font, None)
    }

    /// 縦書きの文字列を、左上が`(x, y)`になるように描きます。`DrawVString`に当たります。
    ///
    /// 文字を上から下へ、行を右から左へ並べます。`(x, y)`は、最初の行の左上です。
    ///
    /// 字形は、時計回りに90度回して描きます。縦書き用のフォント(名前が`@`で始まるもの)を使うと、日本語の文字が正しい向きになります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawNVString")]
    #[doc(alias = "DrawFormatVString")]
    #[doc(alias = "DrawFormatVString2")]
    pub fn draw_v_string(
        &self,
        x: i32,
        y: i32,
        text: impl fmt::Display,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_v_string_to_handle(x, y, text, color, &font)
    }

    /// `font`を使って、[`Dx::draw_v_string`]と同じことをします。`DrawVStringToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawNVStringToHandle")]
    #[doc(alias = "DrawFormatVStringToHandle")]
    #[doc(alias = "DrawFormatVString2ToHandle")]
    pub fn draw_v_string_to_handle(
        &self,
        x: i32,
        y: i32,
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::normal(x, y, true);
        self.draw_arranged(arrangement, true, text, color.into(), font, None)
    }

    /// 小数の座標で、[`Dx::draw_v_string`]と同じことをします。`DrawVStringF`に当たります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawNVStringF")]
    #[doc(alias = "DrawFormatVStringF")]
    #[doc(alias = "DrawFormatVString2F")]
    pub fn draw_v_string_f(
        &self,
        x: f32,
        y: f32,
        text: impl fmt::Display,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_v_string_f_to_handle(x, y, text, color, &font)
    }

    /// `font`を使って、[`Dx::draw_v_string_f`]と同じことをします。`DrawVStringFToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawNVStringFToHandle")]
    #[doc(alias = "DrawFormatVStringFToHandle")]
    #[doc(alias = "DrawFormatVString2FToHandle")]
    pub fn draw_v_string_f_to_handle(
        &self,
        x: f32,
        y: f32,
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::normal(x, y, true);
        self.draw_arranged(arrangement, false, text, color.into(), font, None)
    }

    /// 横書きの文字列を、横と縦に`ex_rate`倍に拡大して描きます。左上が`(x, y)`になります。`DrawExtendString`に当たります。
    ///
    /// 拡大率が1より大きいと、字形の画像を引き伸ばします。きれいに描くには、大きいフォントを使ってください。
    /// 負の値にすると、`(x, y)`を基準に反転します。
    /// [`Dx::set_draw_mode`]で[`DrawMode::Bilinear`](crate::DrawMode::Bilinear)を設定すると、滑らかになります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawExtendNString")]
    #[doc(alias = "DrawExtendFormatString")]
    #[doc(alias = "DrawExtendFormatString2")]
    pub fn draw_extend_string(
        &self,
        x: i32,
        y: i32,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_extend_string_to_handle(x, y, ex_rate, text, color, &font)
    }

    /// `font`を使って、[`Dx::draw_extend_string`]と同じことをします。`DrawExtendStringToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawExtendNStringToHandle")]
    #[doc(alias = "DrawExtendFormatStringToHandle")]
    #[doc(alias = "DrawExtendFormatString2ToHandle")]
    pub fn draw_extend_string_to_handle(
        &self,
        x: i32,
        y: i32,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::extend(x, y, ex_rate, false);
        self.draw_arranged(arrangement, true, text, color.into(), font, None)
    }

    /// 小数の座標で、[`Dx::draw_extend_string`]と同じことをします。`DrawExtendStringF`に当たります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawExtendNStringF")]
    #[doc(alias = "DrawExtendFormatStringF")]
    #[doc(alias = "DrawExtendFormatString2F")]
    pub fn draw_extend_string_f(
        &self,
        x: f32,
        y: f32,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_extend_string_f_to_handle(x, y, ex_rate, text, color, &font)
    }

    /// `font`を使って、[`Dx::draw_extend_string_f`]と同じことをします。`DrawExtendStringFToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawExtendNStringFToHandle")]
    #[doc(alias = "DrawExtendFormatStringFToHandle")]
    #[doc(alias = "DrawExtendFormatString2FToHandle")]
    pub fn draw_extend_string_f_to_handle(
        &self,
        x: f32,
        y: f32,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::extend(x, y, ex_rate, false);
        self.draw_arranged(arrangement, false, text, color.into(), font, None)
    }

    /// 縦書きの文字列を、横と縦に`ex_rate`倍に拡大して描きます。左上が`(x, y)`になります。`DrawExtendVString`に当たります。
    ///
    /// 並べ方は[`Dx::draw_v_string`]、拡大の仕方は[`Dx::draw_extend_string`]と同じです。
    /// `ex_rate`は、描いた文字列の横と縦の倍率です。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawExtendNVString")]
    #[doc(alias = "DrawExtendFormatVString")]
    #[doc(alias = "DrawExtendFormatVString2")]
    pub fn draw_extend_v_string(
        &self,
        x: i32,
        y: i32,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_extend_v_string_to_handle(x, y, ex_rate, text, color, &font)
    }

    /// `font`を使って、[`Dx::draw_extend_v_string`]と同じことをします。`DrawExtendVStringToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawExtendNVStringToHandle")]
    #[doc(alias = "DrawExtendFormatVStringToHandle")]
    #[doc(alias = "DrawExtendFormatVString2ToHandle")]
    pub fn draw_extend_v_string_to_handle(
        &self,
        x: i32,
        y: i32,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::extend(x, y, ex_rate, true);
        self.draw_arranged(arrangement, true, text, color.into(), font, None)
    }

    /// 小数の座標で、[`Dx::draw_extend_v_string`]と同じことをします。`DrawExtendVStringF`に当たります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawExtendNVStringF")]
    #[doc(alias = "DrawExtendFormatVStringF")]
    #[doc(alias = "DrawExtendFormatVString2F")]
    pub fn draw_extend_v_string_f(
        &self,
        x: f32,
        y: f32,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_extend_v_string_f_to_handle(x, y, ex_rate, text, color, &font)
    }

    /// `font`を使って、[`Dx::draw_extend_v_string_f`]と同じことをします。`DrawExtendVStringFToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawExtendNVStringFToHandle")]
    #[doc(alias = "DrawExtendFormatVStringFToHandle")]
    #[doc(alias = "DrawExtendFormatVString2FToHandle")]
    pub fn draw_extend_v_string_f_to_handle(
        &self,
        x: f32,
        y: f32,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::extend(x, y, ex_rate, true);
        self.draw_arranged(arrangement, false, text, color.into(), font, None)
    }

    /// 文字列を、拡大し、回転して描きます。回転の中心が`(x, y)`になります。`DrawRotaString`に当たります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{RotaStringOptions, get_color};
    ///
    /// let options = RotaStringOptions {
    ///     ex_rate: (2.0, 2.0),
    ///     rot_angle: 0.5,
    ///     ..Default::default()
    /// };
    /// dx.draw_rota_string(100, 100, &options, "回転", get_color(255, 255, 255))?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawRotaNString")]
    #[doc(alias = "DrawRotaFormatString")]
    pub fn draw_rota_string(
        &self,
        x: i32,
        y: i32,
        options: &RotaStringOptions,
        text: impl fmt::Display,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_rota_string_to_handle(x, y, options, text, color, &font)
    }

    /// `font`を使って、[`Dx::draw_rota_string`]と同じことをします。`DrawRotaStringToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawRotaNStringToHandle")]
    #[doc(alias = "DrawRotaFormatStringToHandle")]
    pub fn draw_rota_string_to_handle(
        &self,
        x: i32,
        y: i32,
        options: &RotaStringOptions,
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::rota(x, y, options);
        self.draw_arranged(arrangement, true, text, color.into(), font, None)
    }

    /// 小数の座標で、[`Dx::draw_rota_string`]と同じことをします。`DrawRotaStringF`に当たります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawRotaNStringF")]
    #[doc(alias = "DrawRotaFormatStringF")]
    pub fn draw_rota_string_f(
        &self,
        x: f32,
        y: f32,
        options: &RotaStringOptions,
        text: impl fmt::Display,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_rota_string_f_to_handle(x, y, options, text, color, &font)
    }

    /// `font`を使って、[`Dx::draw_rota_string_f`]と同じことをします。`DrawRotaStringFToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawRotaNStringFToHandle")]
    #[doc(alias = "DrawRotaFormatStringFToHandle")]
    pub fn draw_rota_string_f_to_handle(
        &self,
        x: f32,
        y: f32,
        options: &RotaStringOptions,
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::rota(x, y, options);
        self.draw_arranged(arrangement, false, text, color.into(), font, None)
    }

    /// 文字列を、`points`の四角形に合わせて変形して描きます。`DrawModiString`に当たります。
    ///
    /// `points`は、文字列の左上、右上、右下、左下を合わせる位置です。`vertical`が`true`なら、縦書きにします。
    ///
    /// 文字の並ぶ向きは、描き始める位置から、最も遠い画素か、末尾の空白の始まる位置までを四角形に合わせます。
    /// 行の並ぶ向きは、横書きでは描き始める位置から最も下の画素まで、縦書きでは見える文字がある最後の行の左端から
    /// 最も右の画素までです。
    /// 四角形からはみ出す部分は描きません。見える文字がなければ、何も描きません。
    ///
    /// 縁のあるフォントでは、すべての縁の上に、すべての本体を重ねます。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawModiNString")]
    #[doc(alias = "DrawModiFormatString")]
    pub fn draw_modi_string(
        &self,
        points: [(i32, i32); 4],
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        vertical: bool,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_modi_string_to_handle(points, text, color, &font, vertical)
    }

    /// `font`を使って、[`Dx::draw_modi_string`]と同じことをします。`DrawModiStringToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawModiNStringToHandle")]
    #[doc(alias = "DrawModiFormatStringToHandle")]
    pub fn draw_modi_string_to_handle(
        &self,
        points: [(i32, i32); 4],
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        font: &Font,
        vertical: bool,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::modi(points, vertical);
        self.draw_arranged(arrangement, true, text, color.into(), font, None)
    }

    /// 小数の座標で、[`Dx::draw_modi_string`]と同じことをします。`DrawModiStringF`に当たります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawModiNStringF")]
    #[doc(alias = "DrawModiFormatStringF")]
    pub fn draw_modi_string_f(
        &self,
        points: [(f32, f32); 4],
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        vertical: bool,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_modi_string_f_to_handle(points, text, color, &font, vertical)
    }

    /// `font`を使って、[`Dx::draw_modi_string_f`]と同じことをします。`DrawModiStringFToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawModiNStringFToHandle")]
    #[doc(alias = "DrawModiFormatStringFToHandle")]
    pub fn draw_modi_string_f_to_handle(
        &self,
        points: [(f32, f32); 4],
        text: impl fmt::Display,
        color: impl Into<StringColor>,
        font: &Font,
        vertical: bool,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::modi(points, vertical);
        self.draw_arranged(arrangement, false, text, color.into(), font, None)
    }

    /// 整数を、`radix`進数で、左上が`(x, y)`になるように描きます。`DrawNumberToI`に当たります。
    ///
    /// 10より大きい桁には、小文字のアルファベットを使います。負の値は、10進数では`-`を付け、ほかでは2の補数で表します。
    /// 桁をそろえるときなどは、[`Dx::draw_string`]に`format_args!`を渡してください。
    ///
    /// # Errors
    ///
    /// - `radix`が2から36でないとき: [`CoreError::InvalidArgument`]
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    pub fn draw_number_to_i(
        &self,
        x: i32,
        y: i32,
        num: i32,
        radix: u32,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_number_to_i_to_handle(x, y, num, radix, color, &font)
    }

    /// `font`を使って、[`Dx::draw_number_to_i`]と同じことをします。`DrawNumberToIToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// - `radix`が2から36でないとき: [`CoreError::InvalidArgument`]
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    pub fn draw_number_to_i_to_handle(
        &self,
        x: i32,
        y: i32,
        num: i32,
        radix: u32,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        self.draw_string_to_handle(x, y, integer_text(num, radix)?, color, font)
    }

    /// 小数を、小数点以下`length`桁で、左上が`(x, y)`になるように描きます。`DrawNumberToF`に当たります。
    ///
    /// 残りの桁は、最も近い値に丸めます。無限大は`inf`、非数は`NaN`になります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    pub fn draw_number_to_f(
        &self,
        x: i32,
        y: i32,
        num: f64,
        length: u8,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_number_to_f_to_handle(x, y, num, length, color, &font)
    }

    /// `font`を使って、[`Dx::draw_number_to_f`]と同じことをします。`DrawNumberToFToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    pub fn draw_number_to_f_to_handle(
        &self,
        x: i32,
        y: i32,
        num: f64,
        length: u8,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        self.draw_string_to_handle(x, y, float_text(num, length), color, font)
    }

    /// 説明の`note`と整数を、`=`でつないで描きます。`DrawNumberPlusToI`に当たります。
    ///
    /// 数値の表し方は、[`Dx::draw_number_to_i`]と同じです。
    ///
    /// # Errors
    ///
    /// - `radix`が2から36でないとき: [`CoreError::InvalidArgument`]
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    pub fn draw_number_plus_to_i(
        &self,
        x: i32,
        y: i32,
        note: &str,
        num: i32,
        radix: u32,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_number_plus_to_i_to_handle(x, y, note, num, radix, color, &font)
    }

    /// `font`を使って、[`Dx::draw_number_plus_to_i`]と同じことをします。`DrawNumberPlusToIToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// - `radix`が2から36でないとき: [`CoreError::InvalidArgument`]
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[expect(clippy::too_many_arguments, reason = "DxLibの引数に合わせるため")]
    pub fn draw_number_plus_to_i_to_handle(
        &self,
        x: i32,
        y: i32,
        note: &str,
        num: i32,
        radix: u32,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        self.draw_string_to_handle(
            x,
            y,
            format_args!("{note}={}", integer_text(num, radix)?),
            color,
            font,
        )
    }

    /// 説明の`note`と小数を、`=`でつないで描きます。`DrawNumberPlusToF`に当たります。
    ///
    /// 数値の表し方は、[`Dx::draw_number_to_f`]と同じです。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    pub fn draw_number_plus_to_f(
        &self,
        x: i32,
        y: i32,
        note: &str,
        num: f64,
        length: u8,
        color: impl Into<StringColor>,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_number_plus_to_f_to_handle(x, y, note, num, length, color, &font)
    }

    /// `font`を使って、[`Dx::draw_number_plus_to_f`]と同じことをします。`DrawNumberPlusToFToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[expect(clippy::too_many_arguments, reason = "DxLibの引数に合わせるため")]
    pub fn draw_number_plus_to_f_to_handle(
        &self,
        x: i32,
        y: i32,
        note: &str,
        num: f64,
        length: u8,
        color: impl Into<StringColor>,
        font: &Font,
    ) -> Result<(), Error> {
        self.draw_string_to_handle(
            x,
            y,
            format_args!("{note}={}", float_text(num, length)),
            color,
            font,
        )
    }
}

/// Zバッファに書き込むときの色。描画先の色は変えないので、不透明ならどの色でもよい。
const Z_BUFFER_COLOR: StringColor = StringColor {
    body: ColorU8::new(255, 255, 255, 255),
    edge: ColorU8::new(255, 255, 255, 255),
};

/// Zバッファに文字列の形を書き込む関数です。
impl Dx {
    /// 既定のフォントを使って、[`Dx::draw_string_to_handle_to_z_buffer`]と同じことをします。`DrawStringToZBuffer`に当たります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawNStringToZBuffer")]
    #[doc(alias = "DrawFormatStringToZBuffer")]
    pub fn draw_string_to_z_buffer(
        &self,
        x: i32,
        y: i32,
        text: impl fmt::Display,
        write_z_mode: WriteZMode,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_string_to_handle_to_z_buffer(x, y, text, write_z_mode, &font)
    }

    /// 横書きの文字列の形に、Zバッファに値を書き込みます。`DrawStringToHandleToZBuffer`に当たります。
    ///
    /// 色は変わりません。[`Dx::set_use_z_buffer_flag`]などのZバッファの設定によらず、必ず書き込みます。
    /// 字形の、完全に透明でない画素の全体に書き込みます。縁のあるフォントでは、縁にも書き込みます。
    ///
    /// 描く範囲([`Dx::set_draw_area`])の外には書き込みません。描画先にZバッファがなければ、何も変わりません。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, graph: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::WriteZMode;
    ///
    /// // 文字の形を残して、画像を描く。
    /// dx.draw_string_to_z_buffer(10, 10, "切り抜き", WriteZMode::Mask)?;
    /// dx.set_use_z_buffer_flag(true);
    /// dx.draw_graph(0, 0, graph, false)?;
    /// dx.set_use_z_buffer_flag(false);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawNStringToHandleToZBuffer")]
    #[doc(alias = "DrawFormatStringToHandleToZBuffer")]
    pub fn draw_string_to_handle_to_z_buffer(
        &self,
        x: i32,
        y: i32,
        text: impl fmt::Display,
        write_z_mode: WriteZMode,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::normal(x, y, false);
        self.draw_arranged(
            arrangement,
            true,
            text,
            Z_BUFFER_COLOR,
            font,
            Some(write_z_mode),
        )
    }

    /// 既定のフォントを使って、[`Dx::draw_v_string_to_handle_to_z_buffer`]と同じことをします。`DrawVStringToZBuffer`に当たります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawNVStringToZBuffer")]
    #[doc(alias = "DrawFormatVStringToZBuffer")]
    pub fn draw_v_string_to_z_buffer(
        &self,
        x: i32,
        y: i32,
        text: impl fmt::Display,
        write_z_mode: WriteZMode,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_v_string_to_handle_to_z_buffer(x, y, text, write_z_mode, &font)
    }

    /// [`Dx::draw_v_string`]と同じ位置と形で、Zバッファに値を書き込みます。`DrawVStringToHandleToZBuffer`に当たります。
    ///
    /// 書き込む値と範囲は、[`Dx::draw_string_to_handle_to_z_buffer`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawNVStringToHandleToZBuffer")]
    #[doc(alias = "DrawFormatVStringToHandleToZBuffer")]
    pub fn draw_v_string_to_handle_to_z_buffer(
        &self,
        x: i32,
        y: i32,
        text: impl fmt::Display,
        write_z_mode: WriteZMode,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::normal(x, y, true);
        self.draw_arranged(
            arrangement,
            true,
            text,
            Z_BUFFER_COLOR,
            font,
            Some(write_z_mode),
        )
    }

    /// 既定のフォントを使って、[`Dx::draw_extend_string_to_handle_to_z_buffer`]と同じことをします。`DrawExtendStringToZBuffer`に当たります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawExtendNStringToZBuffer")]
    #[doc(alias = "DrawExtendFormatStringToZBuffer")]
    pub fn draw_extend_string_to_z_buffer(
        &self,
        x: i32,
        y: i32,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        write_z_mode: WriteZMode,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_extend_string_to_handle_to_z_buffer(x, y, ex_rate, text, write_z_mode, &font)
    }

    /// [`Dx::draw_extend_string`]と同じ位置と形で、Zバッファに値を書き込みます。`DrawExtendStringToHandleToZBuffer`に当たります。
    ///
    /// 書き込む値と範囲は、[`Dx::draw_string_to_handle_to_z_buffer`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawExtendNStringToHandleToZBuffer")]
    #[doc(alias = "DrawExtendFormatStringToHandleToZBuffer")]
    pub fn draw_extend_string_to_handle_to_z_buffer(
        &self,
        x: i32,
        y: i32,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        write_z_mode: WriteZMode,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::extend(x, y, ex_rate, false);
        self.draw_arranged(
            arrangement,
            true,
            text,
            Z_BUFFER_COLOR,
            font,
            Some(write_z_mode),
        )
    }

    /// 既定のフォントを使って、[`Dx::draw_extend_v_string_to_handle_to_z_buffer`]と同じことをします。`DrawExtendVStringToZBuffer`に当たります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawExtendNVStringToZBuffer")]
    #[doc(alias = "DrawExtendFormatVStringToZBuffer")]
    pub fn draw_extend_v_string_to_z_buffer(
        &self,
        x: i32,
        y: i32,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        write_z_mode: WriteZMode,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_extend_v_string_to_handle_to_z_buffer(x, y, ex_rate, text, write_z_mode, &font)
    }

    /// [`Dx::draw_extend_v_string`]と同じ位置と形で、Zバッファに値を書き込みます。`DrawExtendVStringToHandleToZBuffer`に当たります。
    ///
    /// 書き込む値と範囲は、[`Dx::draw_string_to_handle_to_z_buffer`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawExtendNVStringToHandleToZBuffer")]
    #[doc(alias = "DrawExtendFormatVStringToHandleToZBuffer")]
    pub fn draw_extend_v_string_to_handle_to_z_buffer(
        &self,
        x: i32,
        y: i32,
        ex_rate: (f64, f64),
        text: impl fmt::Display,
        write_z_mode: WriteZMode,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::extend(x, y, ex_rate, true);
        self.draw_arranged(
            arrangement,
            true,
            text,
            Z_BUFFER_COLOR,
            font,
            Some(write_z_mode),
        )
    }

    /// 既定のフォントを使って、[`Dx::draw_rota_string_to_handle_to_z_buffer`]と同じことをします。`DrawRotaStringToZBuffer`に当たります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawRotaNStringToZBuffer")]
    #[doc(alias = "DrawRotaFormatStringToZBuffer")]
    pub fn draw_rota_string_to_z_buffer(
        &self,
        x: i32,
        y: i32,
        options: &RotaStringOptions,
        text: impl fmt::Display,
        write_z_mode: WriteZMode,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_rota_string_to_handle_to_z_buffer(x, y, options, text, write_z_mode, &font)
    }

    /// [`Dx::draw_rota_string`]と同じ位置と形で、Zバッファに値を書き込みます。`DrawRotaStringToHandleToZBuffer`に当たります。
    ///
    /// 書き込む値と範囲は、[`Dx::draw_string_to_handle_to_z_buffer`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawRotaNStringToHandleToZBuffer")]
    #[doc(alias = "DrawRotaFormatStringToHandleToZBuffer")]
    pub fn draw_rota_string_to_handle_to_z_buffer(
        &self,
        x: i32,
        y: i32,
        options: &RotaStringOptions,
        text: impl fmt::Display,
        write_z_mode: WriteZMode,
        font: &Font,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::rota(x, y, options);
        self.draw_arranged(
            arrangement,
            true,
            text,
            Z_BUFFER_COLOR,
            font,
            Some(write_z_mode),
        )
    }

    /// 既定のフォントを使って、[`Dx::draw_modi_string_to_handle_to_z_buffer`]と同じことをします。`DrawModiStringToZBuffer`に当たります。
    ///
    /// # Errors
    ///
    /// - 既定のフォントを作れないとき: [`Dx::create_font_to_handle`]と同じエラー
    /// - ほかは、[`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawModiNStringToZBuffer")]
    #[doc(alias = "DrawModiFormatStringToZBuffer")]
    pub fn draw_modi_string_to_z_buffer(
        &self,
        points: [(i32, i32); 4],
        text: impl fmt::Display,
        write_z_mode: WriteZMode,
        vertical: bool,
    ) -> Result<(), Error> {
        let font = self.default_font_handle()?;
        self.draw_modi_string_to_handle_to_z_buffer(points, text, write_z_mode, &font, vertical)
    }

    /// [`Dx::draw_modi_string`]と同じ位置と形で、Zバッファに値を書き込みます。`DrawModiStringToHandleToZBuffer`に当たります。
    ///
    /// 書き込む値と範囲は、[`Dx::draw_string_to_handle_to_z_buffer`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_string_to_handle`]と同じです。
    #[doc(alias = "DrawModiNStringToHandleToZBuffer")]
    #[doc(alias = "DrawModiFormatStringToHandleToZBuffer")]
    pub fn draw_modi_string_to_handle_to_z_buffer(
        &self,
        points: [(i32, i32); 4],
        text: impl fmt::Display,
        write_z_mode: WriteZMode,
        font: &Font,
        vertical: bool,
    ) -> Result<(), Error> {
        let arrangement = Arrangement::modi(points, vertical);
        self.draw_arranged(
            arrangement,
            true,
            text,
            Z_BUFFER_COLOR,
            font,
            Some(write_z_mode),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 整数を文字列にする() {
        // `_itow_s`の仕様。10進数だけが、符号を付ける。
        for (num, radix, expected) in [
            (0, 10, "0"),
            (0, 2, "0"),
            (-123, 10, "-123"),
            (i32::MIN, 10, "-2147483648"),
            (10, 2, "1010"),
            (255, 16, "ff"),
            (-1, 16, "ffffffff"),
            (i32::MIN, 16, "80000000"),
            (-1, 2, "11111111111111111111111111111111"),
            (35, 36, "z"),
            (36, 36, "10"),
            (i32::MAX, 36, "zik0zj"),
        ] {
            assert_eq!(integer_text(num, radix).unwrap(), expected);
        }
        for radix in [0, 1, 37, u32::MAX] {
            assert!(matches!(
                integer_text(1, radix),
                Err(Error::Core(CoreError::InvalidArgument {
                    name: "radix",
                    ..
                }))
            ));
        }
    }

    #[test]
    fn 小数を文字列にする() {
        // `printf`の`%.*f`の仕様。
        for (num, length, expected) in [
            (1.0, 0, "1"),
            (0.5, 0, "0"),
            (1.5, 0, "2"),
            (-1.25, 1, "-1.2"),
            (0.1, 20, "0.10000000000000000555"),
            (-0.0, 2, "-0.00"),
            (f64::INFINITY, 2, "inf"),
            (f64::NEG_INFINITY, 2, "-inf"),
            (f64::NAN, 2, "NaN"),
        ] {
            assert_eq!(float_text(num, length), expected);
        }
        assert_eq!(float_text(1.0, u8::MAX).len(), 2 + 255);
    }

    #[test]
    fn 文字列に変換できなければエラーを返す() {
        struct Broken;
        impl fmt::Display for Broken {
            fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
                Err(fmt::Error)
            }
        }
        assert_eq!(to_text(format_args!("{}{:02}", "a", 3)).unwrap(), "a03");
        assert!(matches!(
            to_text(Broken),
            Err(Error::Core(CoreError::InvalidArgument { name: "text", .. }))
        ));
    }

    #[test]
    fn 縁の色を省略すると黒になる() {
        let (red, blue) = (ColorU8::new(255, 0, 0, 9), ColorU8::new(0, 0, 255, 8));
        let color = StringColor::from(red);
        assert_eq!((color.body, color.edge), (red, ColorU8::new(0, 0, 0, 255)));
        let color = StringColor::from((red, blue));
        assert_eq!((color.body, color.edge), (red, blue));
    }
}
