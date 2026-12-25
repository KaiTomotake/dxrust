//! 文字の代わりに描く画像と、代替フォント。

use std::{collections::HashSet, mem, rc::Rc};

use super::{Font, FontResource, cache::Glyph, source::Source};
use crate::{CoreError, Dx, Error, FontError, Graph};

/// 文字の代わりに描く画像。
pub(super) struct FontImage {
    pub(super) graph: Graph,
    /// 文字の位置から見た、画像の左上の位置。
    x: i32,
    y: i32,
    /// 次の文字までの幅。
    advance: i32,
    size: (u32, u32),
}

/// 字形のない文字に使うフォント。
pub(super) struct Substitution {
    font: Font,
    /// 描く位置をずらす距離。
    x: i32,
    y: i32,
}

/// 文字の位置に置くもの。
pub(super) enum CharShape {
    Glyph(Rc<Glyph>),
    Image(Rc<FontImage>),
}

impl CharShape {
    /// 文字の位置から見た、左上の位置。
    pub(super) fn position(&self) -> (i32, i32) {
        match self {
            Self::Glyph(glyph) => (glyph.x, glyph.y),
            Self::Image(image) => (image.x, image.y),
        }
    }

    pub(super) fn advance(&self) -> i32 {
        match self {
            Self::Glyph(glyph) => glyph.advance,
            Self::Image(image) => image.advance,
        }
    }

    /// 幅と高さ。見えない文字では0になる。
    pub(super) fn size(&self) -> (u32, u32) {
        match self {
            Self::Glyph(glyph) => glyph.size(),
            Self::Image(image) => image.size,
        }
    }
}

/// 文字を持つフォント。
pub(super) struct FoundFont {
    /// 代替フォントを使わないなら`None`。
    substitution: Option<Font>,
    /// 代替フォントの文字をずらす距離。
    offset: (i64, i64),
    /// 文字の代わりに描く画像。
    image: Option<Rc<FontImage>>,
}

impl FoundFont {
    /// 使うフォントを返す。`main`は、探し始めたフォント。
    pub(super) fn resource<'a>(&'a self, main: &'a FontResource) -> &'a FontResource {
        self.substitution
            .as_ref()
            .map_or(main, |font| font.0.resource())
    }

    pub(super) fn offset(&self) -> (i64, i64) {
        self.offset
    }

    /// 次の文字が`second`のときの、間隔の調整。画像の後では調整しない。
    pub(super) fn kerning(&self, main: &FontResource, first: char, second: char) -> i32 {
        match &self.image {
            Some(_) => 0,
            None => self.resource(main).kerning(first, second),
        }
    }

    /// 描くものを返す。引数は、探したときと同じものを渡す。
    pub(super) fn shape(
        &self,
        main: &FontResource,
        ch: char,
        variation: Option<char>,
    ) -> Result<CharShape, Error> {
        Ok(match &self.image {
            Some(image) => CharShape::Image(Rc::clone(image)),
            None => CharShape::Glyph(self.resource(main).glyph(ch, variation)?),
        })
    }
}

impl FontResource {
    /// 文字を持つフォントを探す。`uses_images`なら、文字の代わりの画像も探す。
    ///
    /// 代替フォントは、登録した順に、それぞれの代替フォントも含めて探す。どこにもなければ、最初に見つけた
    /// GDIのフォントを使い、フォントにない文字を表す記号にする。
    pub(super) fn find(
        &self,
        ch: char,
        variation: Option<char>,
        uses_images: bool,
    ) -> Result<FoundFont, Error> {
        let own = || FoundFont {
            substitution: None,
            offset: (0, 0),
            image: None,
        };
        if matches!(self.source, Source::Gdi(_))
            && self.images.borrow().is_empty()
            && self.substitutions.borrow().is_empty()
        {
            return Ok(own());
        }
        let mut last_resort = None;
        let mut rest = vec![own()];
        let mut visited = HashSet::new();
        while let Some(mut found) = rest.pop() {
            let resource = found.resource(self);
            // 1度調べたフォントには、この文字がない。
            if !visited.insert(&raw const *resource) {
                continue;
            }
            if uses_images && variation.is_none() {
                let image = resource.images.borrow().get(&ch).cloned();
                if image.is_some() {
                    found.image = image;
                    return Ok(found);
                }
            }
            if resource.source.has_glyph(ch)? {
                return Ok(found);
            }
            let (x, y) = found.offset;
            // 後ろから取り出すので、逆の順に加える。
            for substitution in resource.substitutions.borrow().iter().rev() {
                rest.push(FoundFont {
                    substitution: Some(substitution.font.clone()),
                    offset: (x + i64::from(substitution.x), y + i64::from(substitution.y)),
                    image: None,
                });
            }
            if last_resort.is_none() && matches!(resource.source, Source::Gdi(_)) {
                last_resort = Some(found);
            }
        }
        last_resort.ok_or_else(|| FontError::GlyphNotFound { ch }.into())
    }

    /// 縁を描くことがあるか。
    pub(super) fn may_have_edge(&self) -> bool {
        self.edge.is_some() || !self.substitutions.borrow().is_empty()
    }

    /// 代替フォントをたどって、`target`に着くか。
    fn reaches(&self, target: &Self) -> bool {
        let mut visited = HashSet::from([&raw const *self]);
        let mut rest: Vec<Font> = Vec::new();
        let next = |resource: &Self| -> Vec<Font> {
            let substitutions = resource.substitutions.borrow();
            substitutions.iter().map(|sub| sub.font.clone()).collect()
        };
        rest.extend(next(self));
        while let Some(font) = rest.pop() {
            let resource = font.0.resource();
            if visited.insert(&raw const *resource) {
                rest.extend(next(resource));
            }
        }
        visited.contains(&(&raw const *target))
    }
}

impl Drop for FontResource {
    fn drop(&mut self) {
        // 代替フォントが長くつながっていても、破棄の呼び出しが深くならないように、順に取り出す。
        let mut rest = mem::take(self.substitutions.get_mut());
        while let Some(Substitution { font, .. }) = rest.pop() {
            if font.0.is_unique() {
                rest.append(&mut font.0.resource().substitutions.borrow_mut());
            }
        }
    }
}

/// フォントに、画像や別のフォントの文字を加える関数です。
///
/// 終了した[`Dx`]や別の[`Dx`]で作った[`Font`]や[`Graph`]を渡すと、[`Error::HandleOwnerMismatch`]を返します。
///
/// 既定のフォントにも加えられます。ただし、[`Dx::set_font_size`]などで既定のフォントの設定を変えると、加えたものはなくなります。
impl Dx {
    /// 文字の代わりに描く画像を登録します。`AddFontImageToHandle`に当たります。
    ///
    /// `ch`の文字を描くときに、字形の代わりに`graph`を描きます。フォントにない文字も登録できます。
    /// `draw_x`と`draw_y`は、文字を描く位置から見た、画像の左上の位置です。`add_x`は、次の文字までの幅です。
    /// すでに登録した文字なら、新しい画像に替えます。改行には使えません。
    ///
    /// 文字列を描く関数と計測する関数で使います。基本イメージとマスク画面に描く関数では使わず、字形を描きます。
    /// 続きに異体字の番号を表す文字がある場合も、字形を描きます。
    ///
    /// 画像は、文字列と一緒に拡大や回転をし、文字の本体の色を掛けて描きます。元の色のまま描くには、白を指定してください。
    /// 縁は付かず、縁の太さによって位置が変わることもありません。
    /// [`FontOptions::adjust_size`](crate::FontOptions::adjust_size)による行の位置のずれは、字形と同じように加わります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, font: &dxrust::Font) -> Result<(), dxrust::Error> {
    /// use dxrust::get_color;
    ///
    /// // 24×24画素の、ボタンの絵。
    /// let button = dx.load_graph("button_a.png")?;
    /// // 私用領域の文字に割り当てる。
    /// dx.add_font_image_to_handle(font, '\u{e000}', &button, 0, -4, 24)?;
    /// dx.draw_string_to_handle(10, 10, "\u{e000}で決定", get_color(255, 255, 255), font)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - `graph`がキューブマップのとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]で作ったフォントか画像のとき: [`Error::HandleOwnerMismatch`]
    #[doc(alias = "AddFontImageToHandleWithStrLen")]
    pub fn add_font_image_to_handle(
        &self,
        font: &Font,
        ch: char,
        graph: &Graph,
        draw_x: i32,
        draw_y: i32,
        add_x: i32,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let resource = font.get(inner)?;
        let image = FontImage {
            size: graph.drawable_size(inner)?,
            graph: graph.clone(),
            x: draw_x,
            y: draw_y,
            advance: add_x,
        };
        let old = resource.images.borrow_mut().insert(ch, Rc::new(image));
        // 画像の解放は、借用を終えてから行う。
        drop(old);
        Ok(())
    }

    /// 文字の代わりに描く画像の登録を取り消します。`SubFontImageToHandle`に当たります。
    ///
    /// # Errors
    ///
    /// - `ch`に画像を登録していないとき: [`CoreError::InvalidArgument`]
    /// - ほかは、[`Dx::font_state_to_handle`]と同じです。
    #[doc(alias = "SubFontImageToHandleWithStrLen")]
    pub fn sub_font_image_to_handle(&self, font: &Font, ch: char) -> Result<(), Error> {
        let resource = font.get(self.enter())?;
        let old = resource.images.borrow_mut().remove(&ch);
        if old.is_none() {
            return Err(CoreError::invalid_argument("ch", "登録していない文字です").into());
        }
        Ok(())
    }

    /// 代替フォントを登録します。`AddSubstitutionFontToHandle`に当たります。
    ///
    /// `font`にない文字には、`substitution_font`の文字を使います。登録した順に探し、
    /// 代替フォントに代替フォントがあれば、それも探します。文字の代わりの画像も探します。
    ///
    /// どのフォントにもない文字では、次のようになります。
    ///
    /// - `font`がインストールされたフォントなら、`font`の、文字がないことを表す記号を描きます。
    /// - `font`がフォントデータファイルから作ったものなら、最初に見つかるインストールされたフォントの記号を描きます。
    /// - すべてがフォントデータファイルから作ったものなら、[`FontError::GlyphNotFound`]になります。
    ///
    /// `draw_x`と`draw_y`は、代替フォントの文字を描く位置をずらす距離です。
    /// 縦書きでも、横書きの位置で指定します。横書きで文字の高さをそろえると、縦書きでもそろいます。
    ///
    /// 代替フォントの文字には、字間、縁、種類なども代替フォントの設定を使います。行間には、`font`の設定を使います。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{FontOptions, get_color};
    ///
    /// let options = |name: &str| FontOptions {
    ///     name: Some(name.into()),
    ///     ..Default::default()
    /// };
    /// let font = dx.create_font_to_handle(&options("Arial"))?;
    /// let japanese = dx.create_font_to_handle(&options("Yu Gothic"))?;
    /// dx.add_substitution_font_to_handle(&font, &japanese, 0, 0)?;
    /// dx.draw_string_to_handle(10, 10, "Hello こんにちは", get_color(255, 255, 255), &font)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - `substitution_font`が、`font`自身か、`font`を直接か間接に代替フォントにしているとき: [`CoreError::InvalidArgument`]
    /// - ほかは、[`Dx::font_state_to_handle`]と同じです。
    pub fn add_substitution_font_to_handle(
        &self,
        font: &Font,
        substitution_font: &Font,
        draw_x: i32,
        draw_y: i32,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let resource = font.get(inner)?;
        if substitution_font.get(inner)?.reaches(resource) {
            let reason = "代替フォントをたどると元のフォントに戻るため、登録できません";
            return Err(CoreError::invalid_argument("substitution_font", reason).into());
        }
        resource.substitutions.borrow_mut().push(Substitution {
            font: substitution_font.clone(),
            x: draw_x,
            y: draw_y,
        });
        Ok(())
    }

    /// 代替フォントの登録を取り消します。`SubSubstitutionFontToHandle`に当たります。
    ///
    /// 同じフォントを2回以上登録していれば、最初のものを取り消します。
    ///
    /// # Errors
    ///
    /// - `substitution_font`を登録していないとき: [`CoreError::InvalidArgument`]
    /// - ほかは、[`Dx::font_state_to_handle`]と同じです。
    pub fn sub_substitution_font_to_handle(
        &self,
        font: &Font,
        substitution_font: &Font,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let resource = font.get(inner)?;
        substitution_font.get(inner)?;
        let mut substitutions = resource.substitutions.borrow_mut();
        let index = substitutions
            .iter()
            .position(|sub| sub.font.0.same_resource(&substitution_font.0))
            .ok_or(CoreError::invalid_argument(
                "substitution_font",
                "登録していないフォントです",
            ))?;
        substitutions.remove(index);
        Ok(())
    }
}
