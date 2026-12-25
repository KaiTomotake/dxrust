//! フォントを指定しない関数が使う、既定のフォント。

use std::cell::{Cell, RefCell};

use super::{CharSet, Font, FontDrawType, FontOptions, FontResource, FontType};
use crate::{CoreError, Dx, DxBuilder, Error, app::Inner, callback::PanicStore};

/// 初期化前の、フォントの設定。
#[derive(Debug, Clone, Default)]
pub(crate) struct FontConfig {
    default_font: FontOptions,
}

impl FontConfig {
    pub(crate) fn validate(&self) -> Result<(), CoreError> {
        self.default_font.validate()
    }
}

/// 初期化後の、フォントの状態。
pub(crate) struct FontState {
    /// 既定のフォントを作る設定。検証済みである。
    options: RefCell<FontOptions>,
    /// `options`で作ったフォント。最初に使うときと、設定を変えた後に使うときに作る。
    default_font: RefCell<Option<Font>>,
    /// `change_font_from_handle`で設定したフォント。
    user_font: RefCell<Option<Font>>,
    space: Cell<i32>,
    line_space: Cell<Option<i32>>,
    only_draw_type: Cell<FontDrawType>,
    ignore_lf: Cell<bool>,
}

impl FontState {
    pub(crate) fn new(config: &FontConfig) -> Self {
        Self {
            options: RefCell::new(config.default_font.clone()),
            default_font: RefCell::default(),
            user_font: RefCell::default(),
            space: Cell::default(),
            line_space: Cell::default(),
            only_draw_type: Cell::default(),
            ignore_lf: Cell::default(),
        }
    }

    pub(super) fn only_draw_type(&self) -> FontDrawType {
        self.only_draw_type.get()
    }

    pub(super) fn ignore_lf(&self) -> bool {
        self.ignore_lf.get()
    }

    /// 持っているフォントを手放す。
    pub(crate) fn release(&self, panics: &PanicStore) {
        // フォントの画像の破棄は、利用者の作成元を破棄することがある。
        panics.catch(|| drop(self.default_font.take()));
        panics.catch(|| drop(self.user_font.take()));
    }

    /// 既定のフォントの設定を変える。変わらなければ、作ったフォントを残す。
    fn change(&self, change: impl FnOnce(&mut FontOptions)) -> Result<(), CoreError> {
        let mut options = self.options.borrow().clone();
        change(&mut options);
        options.validate()?;
        self.set(options);
        Ok(())
    }

    /// `options`は、検証済みでなければならない。
    fn set(&self, options: FontOptions) {
        if *self.options.borrow() != options {
            self.options.replace(options);
            self.default_font.take();
        }
    }

    /// 作ってあれば、既定のフォントの資源を`f`に渡す。
    fn with_default_font(&self, inner: &Inner, f: impl FnOnce(&FontResource)) {
        if let Some(font) = &*self.default_font.borrow()
            && let Ok(resource) = font.get(inner)
        {
            f(resource);
        }
    }

    /// 現在の設定の既定のフォントを返す。なければ作る。
    fn default_font(&self, inner: &Inner) -> Result<Font, Error> {
        if let Some(font) = &*self.user_font.borrow() {
            return Ok(font.clone());
        }
        if let Some(font) = &*self.default_font.borrow() {
            return Ok(font.clone());
        }
        // OSの関数を呼ぶ前に、借用を終える。
        let options = self.options.borrow().clone();
        let font = Font::new(inner, &options)?;
        let resource = font.get(inner)?;
        resource.space.set(self.space.get());
        resource.line_space.set(self.line_space.get());
        self.default_font.replace(Some(font.clone()));
        Ok(font)
    }
}

/// 既定のフォントの初期化前の設定です。
impl DxBuilder {
    /// 既定のフォントの設定を決めます。初期化前に呼ぶ`SetDefaultFontState`や`SetFontSize`などに当たります。
    ///
    /// 範囲にない値は、[`DxBuilder::init`]が[`CoreError::InvalidArgument`]にします。
    pub fn default_font_state(mut self, options: FontOptions) -> Self {
        self.font.default_font = options;
        self
    }
}

/// フォントを指定しない関数が使う、既定のフォントの関数です。
///
/// 設定を変えても、フォントは、次に使うときまで作りません。続けて設定を変えても、作るのは1回です。
/// 値を取得する関数は、フォントがなければ作るため、[`Dx::create_font_to_handle`]と同じエラーを返します。
///
/// [`Dx::change_font_from_handle`]でフォントを設定している間は、値を取得する関数は、そのフォントの値を返します。
/// 設定を変える関数は、そのフォントを変えません。設定を解除した後に効果が現れます。
impl Dx {
    /// 既定のフォントの設定をまとめて変えます。`SetDefaultFontState`に当たります。字間と行間は変わりません。
    ///
    /// # Errors
    ///
    /// `options`の値が、[`FontOptions`]の説明にある範囲にないとき、[`CoreError::InvalidArgument`]を返します。
    /// 設定は変わりません。
    #[doc(alias = "SetDefaultFontStateWithStrLen")]
    pub fn set_default_font_state(&self, options: &FontOptions) -> Result<(), Error> {
        Ok(self
            .enter()
            .font
            .change(|current| current.clone_from(options))?)
    }

    /// 既定のフォントの、名前と文字セットを変えます。`ChangeFont`に当たります。
    ///
    /// 値の意味は、[`FontOptions::name`]と[`FontOptions::char_set`]と同じです。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// dx.change_font(Some("Yu Gothic"), None)?;
    /// dx.set_font_size(24)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// `name`が空か、長すぎるか、ヌル文字を含むとき、[`CoreError::InvalidArgument`]を返します。設定は変わりません。
    #[doc(alias = "ChangeFontWithStrLen")]
    pub fn change_font(&self, name: Option<&str>, char_set: Option<CharSet>) -> Result<(), Error> {
        Ok(self.enter().font.change(|options| {
            options.name = name.map(Into::into);
            options.char_set = char_set;
        })?)
    }

    /// 既定のフォントの、字形の描き方と縁の太さを変えます。`ChangeFontType`に当たります。
    ///
    /// `edge_size`が0なら、縁を付けません。`DX_FONTTYPE_EDGE`には、[`FontType::Normal`]と1が当たります。
    ///
    /// # Errors
    ///
    /// 今の文字の大きさでは使えない描き方のとき([`FontOptions::size`])、[`CoreError::InvalidArgument`]を返します。
    /// 設定は変わりません。
    pub fn change_font_type(&self, font_type: FontType, edge_size: u8) -> Result<(), Error> {
        Ok(self.enter().font.change(|options| {
            options.font_type = font_type;
            options.edge_size = edge_size;
        })?)
    }

    /// 既定のフォントの、文字の大きさを変えます。`SetFontSize`に当たります。
    ///
    /// 大きさを変えると、次に使うときにフォントを作り直します。複数の大きさを交互に使うときは、
    /// [`Dx::create_font_to_handle`]で、大きさごとにフォントを作ってください。
    ///
    /// # Errors
    ///
    /// `size`が、[`FontOptions::size`]の説明にある範囲にないとき、[`CoreError::InvalidArgument`]を返します。設定は変わりません。
    pub fn set_font_size(&self, size: u32) -> Result<(), Error> {
        Ok(self.enter().font.change(|options| options.size = size)?)
    }

    /// 既定のフォントの、文字の太さを変えます。`SetFontThickness`に当たります。
    ///
    /// # Errors
    ///
    /// `thickness`が10を超えるとき、[`CoreError::InvalidArgument`]を返します。設定は変わりません。
    pub fn set_font_thickness(&self, thickness: u32) -> Result<(), Error> {
        Ok(self
            .enter()
            .font
            .change(|options| options.thickness = thickness)?)
    }

    /// 既定のフォントとして使うフォントを設定します。`ChangeFontFromHandle`に当たります。
    ///
    /// `None`なら、設定を解除し、[`Dx::set_default_font_state`]などの設定で作るフォントに戻します。
    ///
    /// # Errors
    ///
    /// 終了した[`Dx`]か別の[`Dx`]で作ったフォントのとき、[`Error::HandleOwnerMismatch`]を返します。
    pub fn change_font_from_handle(&self, font: Option<&Font>) -> Result<(), Error> {
        let inner = self.enter();
        if let Some(font) = font {
            font.get(inner)?;
        }
        inner.font.user_font.replace(font.cloned());
        Ok(())
    }

    /// 既定のフォントを返します。`GetDefaultFontHandle`に当たります。
    ///
    /// 後から設定を変えても、返した値のフォントは変わりません。
    ///
    /// # Errors
    ///
    /// フォントを作れないとき、[`Dx::create_font_to_handle`]と同じエラーを返します。
    pub fn default_font_handle(&self) -> Result<Font, Error> {
        let inner = self.enter();
        inner.font.default_font(inner)
    }

    /// 既定のフォントの字間を設定します。`SetFontSpace`に当たります。負の値で狭くなります。
    ///
    /// フォントの設定を変えても、字間は残ります。
    pub fn set_font_space(&self, pixel: i32) {
        let inner = self.enter();
        inner.font.space.set(pixel);
        inner
            .font
            .with_default_font(inner, |font| font.space.set(pixel));
    }

    /// 既定のフォントの、改行したときに進む高さを設定します。`SetFontLineSpace`に当たります。
    ///
    /// フォントの設定を変えても、この値は残ります。
    pub fn set_font_line_space(&self, pixel: i32) {
        let inner = self.enter();
        inner.font.line_space.set(Some(pixel));
        inner
            .font
            .with_default_font(inner, |font| font.line_space.set(Some(pixel)));
    }

    /// 既定のフォントの、[`Dx::font_name_to_handle`]の値を返します。`GetFontName`に当たります。
    pub fn font_name(&self) -> Result<String, Error> {
        self.font_name_to_handle(&self.default_font_handle()?)
    }

    /// 既定のフォントの、文字の大きさを返します。`GetFontSize`に当たります。
    pub fn font_size(&self) -> Result<u32, Error> {
        self.font_size_to_handle(&self.default_font_handle()?)
    }

    /// 既定のフォントの、縁の太さを返します。`GetFontEdgeSize`に当たります。縁がなければ0です。
    pub fn font_edge_size(&self) -> Result<u8, Error> {
        self.font_edge_size_to_handle(&self.default_font_handle()?)
    }

    /// 既定のフォントの字間を返します。`GetFontSpace`に当たります。
    pub fn font_space(&self) -> Result<i32, Error> {
        self.font_space_to_handle(&self.default_font_handle()?)
    }

    /// 既定のフォントの、改行したときに進む高さを返します。`GetFontLineSpace`に当たります。
    pub fn font_line_space(&self) -> Result<i32, Error> {
        self.font_line_space_to_handle(&self.default_font_handle()?)
    }

    /// 既定のフォントの、字形を保存しておく文字の数を返します。`GetFontMaxCacheCharNum`に当たります。
    pub fn font_max_cache_char_num(&self) -> Result<u32, Error> {
        self.font_max_cache_char_num_to_handle(&self.default_font_handle()?)
    }

    /// 既定のフォントの、[`Dx::font_max_width_to_handle`]の値を返します。`GetFontMaxWidth`に当たります。
    pub fn font_max_width(&self) -> Result<i32, Error> {
        self.font_max_width_to_handle(&self.default_font_handle()?)
    }

    /// 既定のフォントの、[`Dx::font_ascent_to_handle`]の値を返します。`GetFontAscent`に当たります。
    pub fn font_ascent(&self) -> Result<i32, Error> {
        self.font_ascent_to_handle(&self.default_font_handle()?)
    }

    /// 縁のある文字の、どの部分を描くかを設定します。`SetFontOnlyDrawType`に当たります。
    ///
    /// すべてのフォントの、画面に描く関数で使います。基本イメージへの転送では使いません。
    pub fn set_font_only_draw_type(&self, draw_type: FontDrawType) {
        self.enter().font.only_draw_type.set(draw_type);
    }

    /// [`Dx::set_font_only_draw_type`]で設定した値を返します。`GetFontOnlyDrawType`に当たります。
    pub fn font_only_draw_type(&self) -> FontDrawType {
        self.enter().font.only_draw_type.get()
    }

    /// 文字列の中の改行(`\n`)を無視するかを設定します。`SetFontIgnoreLFFlag`に当たります。既定値は`false`です。
    ///
    /// すべてのフォントで使います。
    #[doc(alias = "SetFontIgnoreLFFlag")]
    pub fn set_font_ignore_lf_flag(&self, ignore: bool) {
        self.enter().font.ignore_lf.set(ignore);
    }

    /// 文字列の中の改行を無視するかを返します。`GetFontIgnoreLFFlag`に当たります。
    #[doc(alias = "GetFontIgnoreLFFlag")]
    pub fn font_ignore_lf_flag(&self) -> bool {
        self.enter().font.ignore_lf.get()
    }
}
