//! 描く範囲を画素ごとに制限する、マスク画面とマスク。

pub(super) mod render;

use dxrust_core::{
    BaseImage,
    BaseImageMut,
    BaseImageRef,
    ColorData,
    ImageData,
    ImageError,
    Palette,
};
use windows::Win32::Foundation::E_OUTOFMEMORY;

use self::render::{MaskTexture, MaskWorks};
use super::{
    Graphics,
    graph::{Graph, image_error},
    graph_div::GraphDivision,
    graph_options::GraphOptions,
    graph_source::GraphSource,
};
#[cfg(doc)]
use crate::CoreError;
use crate::{Dx, Error, GraphicsError, Rect, error::OsError};

/// マスク画面に描く、1画素が1バイトのマスクです。DxLibのマスクハンドルに当たります。
///
/// 値が0の画素は「描く」、255の画素は「描かない」を表します。
/// [`Dx::set_mask_reverse_effect_flag`]で、逆にできます。1から254までの値は、どちらの場合も「描かない」になります。
///
/// `Dx`を使わない普通の値で、メモリに置きます。破棄すると解放するため、`DeleteMask`と`InitMask`に当たる関数はありません。
///
/// 画像から作るには、[`Dx::load_mask`]と[`Dx::create_mask`]を使います。
///
/// ```
/// use dxrust::Mask;
///
/// # fn main() -> Result<(), dxrust::ImageError> {
/// // 1画素おきに描く、市松模様のマスク。
/// let checker = Mask::from_data(2, 2, vec![0, 255, 255, 0])?;
/// assert_eq!(checker.size(), (2, 2));
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[doc(alias = "DeleteMask")]
#[doc(alias = "InitMask")]
pub struct Mask {
    width: u32,
    height: u32,
    /// 左上から右へ、上から下へ並ぶ。長さは`width * height`。
    data: Vec<u8>,
}

/// マスクの画素の数。大きすぎれば`Error`を返す。
fn pixel_num(width: u32, height: u32) -> Result<usize, ImageError> {
    let valid = 1..=i32::MAX as u32;
    if valid.contains(&width)
        && valid.contains(&height)
        && let Some(num) = (width as usize).checked_mul(height as usize)
    {
        Ok(num)
    } else {
        Err(ImageError::InvalidSize { width, height })
    }
}

/// すべての値が`value`のデータを作る。
fn filled(num: usize, value: u8) -> Result<Vec<u8>, ImageError> {
    let mut data = Vec::new();
    data.try_reserve_exact(num)
        .map_err(|_| ImageError::OutOfMemory { bytes: num })?;
    data.resize(num, value);
    Ok(data)
}

/// 左上が`(x, y)`で、大きさが`size`の範囲のうち、`area`の内側にある部分。
fn overlap(area: Rect, (x, y): (i32, i32), size: (u32, u32)) -> Option<Rect> {
    let axis = |start: i32, size: u32, area_start: i32, area_end: i32| {
        let end = i64::from(start) + i64::from(size);
        // `area_end`以下なので、`i32`に収まる。
        (
            start.max(area_start),
            end.min(area_end.into()).max(i32::MIN.into()) as i32,
        )
    };
    let (left, right) = axis(x, size.0, area.left, area.right);
    let (top, bottom) = axis(y, size.1, area.top, area.bottom);
    let rect = Rect::new(left, top, right, bottom);
    (!rect.is_empty()).then_some(rect)
}

impl Mask {
    /// すべての値が0のマスクを作ります。`MakeMask`に当たります。
    ///
    /// # Errors
    ///
    /// - 幅か高さが0か、大きすぎるとき: [`ImageError::InvalidSize`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    #[doc(alias = "MakeMask")]
    pub fn new(width: u32, height: u32) -> Result<Self, ImageError> {
        Self::with_value(width, height, 0)
    }

    fn with_value(width: u32, height: u32, value: u8) -> Result<Self, ImageError> {
        Ok(Self {
            width,
            height,
            data: filled(pixel_num(width, height)?, value)?,
        })
    }

    /// 値を並べたデータから作ります。`MakeMask`と`SetDataToMask`に当たります。
    ///
    /// `data`には、左上から右へ、上から下へ、1画素を1バイトで並べます。行の間に余白は入れません。
    ///
    /// # Errors
    ///
    /// - 幅か高さが0か、大きすぎるとき: [`ImageError::InvalidSize`]
    /// - `data`の長さが、幅と高さの積と違うとき: [`ImageError::InvalidDataSize`]
    #[doc(alias = "SetDataToMask")]
    pub fn from_data(width: u32, height: u32, data: Vec<u8>) -> Result<Self, ImageError> {
        let required = pixel_num(width, height)?;
        let actual = data.len();
        if actual != required {
            return Err(ImageError::InvalidDataSize { required, actual });
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    /// 幅と高さを返します。`GetMaskSize`に当たります。
    #[doc(alias = "GetMaskSize")]
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// 値を、左上から右へ、上から下へ並べて返します。
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// 値を書き換えられるように返します。並び方は、[`data`](Self::data)と同じです。
    #[doc(alias = "SetDataToMask")]
    pub fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }

    /// 値を借用する、読み取り専用のイメージを返します。`GetMaskBaseImageInfo`に当たります。
    ///
    /// 形式は、番号がマスクの値と同じ、灰色のパレットを持つ8ビットです。
    #[doc(alias = "GetMaskBaseImageInfo")]
    pub fn base_image(&self) -> BaseImageRef<'_> {
        gray_image(self.size(), &self.data[..])
    }

    /// 値を借用する、書き換えられるイメージを返します。`GetMaskBaseImageInfo`に当たります。
    ///
    /// 形式は、[`base_image`](Self::base_image)と同じです。イメージに図形や文字列を描くと、マスクの値が変わります。
    ///
    /// ```
    /// use dxrust::{Mask, get_color};
    ///
    /// # fn main() -> Result<(), dxrust::ImageError> {
    /// // 円の内側だけに描くマスク。
    /// let mut mask = Mask::new(64, 64)?;
    /// mask.data_mut().fill(255);
    /// mask.base_image_mut().draw_circle(32, 32, 30, get_color(0, 0, 0), true);
    /// assert_eq!(mask.data()[32 * 64 + 32], 0);
    /// assert_eq!(mask.data()[0], 255);
    /// # Ok(())
    /// # }
    /// ```
    #[doc(alias = "GetMaskBaseImageInfo")]
    pub fn base_image_mut(&mut self) -> BaseImageMut<'_> {
        gray_image(self.size(), &mut self.data[..])
    }

    /// `image`の、左上が`(x, y)`でマスクと同じ大きさの範囲から、値を写します。`GraphImageBltToMask`に当たります。
    ///
    /// 青の成分を、8ビットにしてマスクの値にします。ほかの成分は使いません。
    ///
    /// `BmpBltToMask`と同じことは、[`DibGraph::base_image`](crate::DibGraph::base_image)が返すイメージを渡すとできます。
    ///
    /// # Errors
    ///
    /// どちらの場合も、マスクは変わりません。
    ///
    /// - 範囲が`image`からはみ出すとき: [`ImageError::InvalidRect`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    #[doc(alias = "GraphImageBltToMask")]
    #[doc(alias = "BmpBltToMask")]
    pub fn blt_base_image<D: ImageData>(
        &mut self,
        image: &BaseImage<D>,
        x: i32,
        y: i32,
    ) -> Result<(), ImageError> {
        let (width, height) = self.size();
        let rect = Rect::new(
            x,
            y,
            x.saturating_add_unsigned(width),
            y.saturating_add_unsigned(height),
        );
        let source = image.derivation(rect)?;
        // 端に達して縮んだ範囲は、イメージに収まらないので、ここまでに`Error`になる。
        let mut converted = BaseImage::new(width, height, ColorData::XRGB8)?;
        source.blt(&mut converted, 0, 0);
        let pixels = converted.rows().flat_map(|row| row.as_chunks::<4>().0);
        for (value, pixel) in self.data.iter_mut().zip(pixels) {
            // 青、緑、赤、使わない値の順に並ぶ。
            *value = pixel[0];
        }
        Ok(())
    }

    /// `image`の`rect`の範囲から作る。
    fn from_base_image(image: &BaseImage, rect: Rect) -> Result<Self, ImageError> {
        let mut mask = Self::new(rect.width(), rect.height())?;
        mask.blt_base_image(image, rect.left, rect.top)?;
        Ok(mask)
    }

    /// `y`行目の、`left`から右の値。
    fn row(&self, left: usize, y: usize) -> &[u8] {
        let width = self.width as usize;
        &self.data[y * width + left..(y + 1) * width]
    }

    /// `rect`の行ごとに、Y座標と値を渡す。`rect`は、マスクの内側になければならない。
    fn rows_mut(&mut self, rect: Rect) -> impl Iterator<Item = (i32, &mut [u8])> {
        let columns = rect.left as usize..rect.right as usize;
        self.data
            .chunks_exact_mut(self.width as usize)
            .zip(0..)
            .skip(rect.top as usize)
            .take(rect.height() as usize)
            .map(move |(row, y)| (y, &mut row[columns.clone()]))
    }
}

/// `data`を画素とする、灰色のパレットを持つイメージ。
fn gray_image<D: ImageData>((width, height): (u32, u32), data: D) -> BaseImage<D> {
    let color_data = ColorData::Palette8 { alpha: false };
    let mut image = BaseImage::from_raw(width, height, color_data, width as usize, data)
        .expect("マスクの大きさと値の数は、常に合っている");
    if let Some(palette) = image.palette_mut() {
        *palette = Palette::gray();
    }
    image
}

/// [`Dx::draw_mask`]が、マスク画面にマスクを書き込む方法です。DxLibの`DX_MASKTRANS_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MaskTransMode {
    /// 値が255の部分を透過します。元の値とビットごとの論理積にします。
    #[doc(alias = "DX_MASKTRANS_WHITE")]
    White,
    /// 値が0の部分を透過します。元の値とビットごとの論理和にします。
    #[doc(alias = "DX_MASKTRANS_BLACK")]
    Black,
    /// 透過せずに、上書きします。
    #[default]
    #[doc(alias = "DX_MASKTRANS_NONE")]
    None,
}

/// [`Dx::set_mask_screen_graph`]の画像のうち、マスクとして使う成分です。DxLibの`DX_MASKGRAPH_CH_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MaskChannel {
    /// アルファ。アルファを持たない画像では、255とみなします。
    #[default]
    #[doc(alias = "DX_MASKGRAPH_CH_A")]
    Alpha,
    /// 赤。
    #[doc(alias = "DX_MASKGRAPH_CH_R")]
    Red,
    /// 緑。
    #[doc(alias = "DX_MASKGRAPH_CH_G")]
    Green,
    /// 青。
    #[doc(alias = "DX_MASKGRAPH_CH_B")]
    Blue,
}

/// マスク画面と、マスクの設定。
#[derive(Default)]
pub(super) struct MaskState {
    /// 作っていなければ`None`。
    screen: Option<MaskScreen>,
    /// マスクを使って描く設定か。
    enabled: bool,
    reverse: bool,
    /// マスク画面の代わりに使う画像。
    graph: Option<Graph>,
    channel: MaskChannel,
    /// 描くときの作業用のテクスチャ。最初に使うときに作る。
    works: Option<MaskWorks>,
}

impl MaskState {
    /// デバイスに属するものを手放す。マスク画面の値と設定は残す。
    pub(super) fn without_device(mut self) -> Self {
        self.works = None;
        if let Some(screen) = &mut self.screen {
            screen.texture = None;
        }
        self
    }

    /// 捨てた画像を外して返す。
    pub(super) fn remove_deleted_graph(&mut self) -> Option<Graph> {
        self.graph.take_if(|graph| graph.is_deleted())
    }

    /// マスクを使って描く設定か。
    pub(super) const fn is_enabled(&self) -> bool {
        self.enabled
    }
}

/// マスク画面。
pub(crate) struct MaskScreen {
    mask: Mask,
    /// 全体を最後に塗った値。広げた部分の値にする。
    background: u8,
    /// 最初に描くときに作る。
    texture: Option<MaskTexture>,
}

impl MaskScreen {
    fn new((width, height): (u32, u32)) -> Result<Self, ImageError> {
        Ok(Self {
            mask: Mask::new(width, height)?,
            background: 0,
            texture: None,
        })
    }

    /// `size`の描画先を覆う大きさに広げる。すでにある部分の値は変えない。
    fn fit(&mut self, size: (u32, u32)) -> Result<(), GraphicsError> {
        let (width, height) = self.mask.size();
        let new_size = (width.max(size.0), height.max(size.1));
        if new_size == (width, height) {
            return Ok(());
        }
        // 描画先のテクスチャを作れた大きさなので、失敗するのはメモリが足りないときだけである。
        let mut mask = Mask::with_value(new_size.0, new_size.1, self.background)
            .map_err(|_| OsError::new("Vec::try_reserve_exact", E_OUTOFMEMORY))?;
        let rows = self.mask.data.chunks_exact(width as usize);
        for (dest, source) in mask.data.chunks_exact_mut(new_size.0 as usize).zip(rows) {
            dest[..source.len()].copy_from_slice(source);
        }
        self.mask = mask;
        self.texture = None;
        Ok(())
    }

    /// `rect`の行ごとに、Y座標と値を`write`に渡す。`rect`は、マスク画面の内側になければならない。
    fn write(&mut self, rect: Rect, mut write: impl FnMut(i32, &mut [u8])) {
        for (y, row) in self.mask.rows_mut(rect) {
            write(y, row);
        }
        if let Some(texture) = &mut self.texture {
            texture.mark(rect);
        }
    }

    /// `mask`の左上を`(x, y)`に合わせて、`area`の内側に書き込む。
    fn draw(&mut self, area: Rect, (x, y): (i32, i32), mask: &Mask, trans_mode: MaskTransMode) {
        let Some(rect) = overlap(area, (x, y), mask.size()) else {
            return;
        };
        // 重なる範囲の中なので、差は0以上で、マスクの大きさに収まる。
        let offset = |value: i32, start: i32| (i64::from(value) - i64::from(start)) as usize;
        self.write(rect, |row_y, row| {
            let source = mask.row(offset(rect.left, x), offset(row_y, y));
            for (dest, &source) in row.iter_mut().zip(source) {
                match trans_mode {
                    MaskTransMode::White => *dest &= source,
                    MaskTransMode::Black => *dest |= source,
                    MaskTransMode::None => *dest = source,
                }
            }
        });
    }

    /// `rect`の左上から`mask`を並べて、`area`の内側に書き込む。
    fn draw_fill(&mut self, area: Rect, rect: Rect, mask: &Mask) {
        let Some(visible) = area.intersect(rect) else {
            return;
        };
        let (width, height) = mask.size();
        // 並べたマスクの中の位置。`value`は`start`以上である。
        let position = |value: i32, start: i32, size: u32| {
            ((i64::from(value) - i64::from(start)) % i64::from(size)) as usize
        };
        let left = position(visible.left, rect.left, width);
        self.write(visible, |y, row| {
            let source = mask.row(0, position(y, rect.top, height));
            for (dest, &source) in row.iter_mut().zip(source.iter().cycle().skip(left)) {
                *dest = source;
            }
        });
    }

    /// 左上が`position`で、大きさが`size`の範囲のうち、`covers`が`true`を返す画素を`value`にする。
    /// `covers`には、範囲の左上から見た座標を渡す。`area`の外は変えない。
    pub(crate) fn draw_shape(
        &mut self,
        area: Rect,
        (x, y): (i32, i32),
        size: (u32, u32),
        value: u8,
        covers: impl Fn(i32, i32) -> bool,
    ) {
        let Some(rect) = overlap(area, (x, y), size) else {
            return;
        };
        self.write(rect, |row_y, row| {
            for (dest, column) in row.iter_mut().zip(rect.left..) {
                if covers(column - x, row_y - y) {
                    *dest = value;
                }
            }
        });
    }
}

/// マスク画面に書き込む値。
pub(crate) fn mask_value(flag: bool) -> u8 {
    if flag { 255 } else { 0 }
}

impl Graphics {
    /// マスクの設定を変える。まだ描いていないものは、先に、変える前の設定で描く。
    fn update_mask<R>(
        &self,
        update: impl FnOnce(&mut MaskState) -> Result<R, Error>,
    ) -> Result<R, Error> {
        self.render_vertex()?;
        update(&mut self.mask.borrow_mut())
    }

    /// 現在の描画先を覆う大きさのマスク画面と、設定された描く範囲を、`write`に渡す。
    pub(crate) fn write_mask_screen<R>(
        &self,
        area: impl FnOnce((u32, u32)) -> Rect,
        write: impl FnOnce(&mut MaskScreen, Rect) -> Result<R, Error>,
    ) -> Result<R, Error> {
        self.check_not_shadow_map()?;
        self.update_mask(|state| {
            let size = self.target.borrow().screen.size();
            let screen = state
                .screen
                .as_mut()
                .ok_or(GraphicsError::MaskScreenNotCreated)?;
            screen.fit(size)?;
            write(screen, area(size))
        })
    }
}

/// マスクにする画像を読み込む設定。
pub(super) fn mask_options() -> GraphOptions {
    GraphOptions {
        alpha_image_load: false,
        ..Default::default()
    }
}

/// `image`の全体から、マスクを作る。
pub(super) fn whole_mask(image: &BaseImage) -> Result<Mask, Error> {
    Mask::from_base_image(image, image.rect()).map_err(image_error)
}

/// `image`を分割したマスクを作る。`division`は、先に確かめておく。
pub(super) fn divided_masks(
    image: &BaseImage,
    division: &GraphDivision,
) -> Result<Vec<Mask>, Error> {
    let areas = division
        .areas(image.width(), image.height(), false)
        .map_err(image_error)?;
    let mut masks = Vec::new();
    masks.try_reserve_exact(areas.len()).map_err(|_| {
        let bytes = areas.len().saturating_mul(size_of::<Mask>());
        image_error(ImageError::OutOfMemory { bytes })
    })?;
    for area in areas {
        masks.push(Mask::from_base_image(image, area.pixels).map_err(image_error)?);
    }
    Ok(masks)
}

/// マスクの読み込みと作成の関数です。
///
/// 画像の青の成分を、マスクの値にします。アルファと、名前に`_a`を付けたアルファマスクのファイルは使いません。
impl Dx {
    /// 画像ファイルからマスクを作ります。`LoadMask`に当たります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::MaskTransMode;
    ///
    /// let hole = dx.load_mask("hole.bmp")?;
    /// dx.create_mask_screen()?;
    /// dx.fill_mask_screen(true)?;
    /// dx.draw_mask(100, 100, &hole, MaskTransMode::None)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Dx::create_mask`]と同じです。ファイルを読み込めないときは、[`Dx::create_graph_image_to_file`]と同じエラーを返します。
    #[doc(alias = "LoadMaskWithStrLen")]
    pub fn load_mask(&self, path: impl AsRef<std::path::Path>) -> Result<Mask, Error> {
        self.create_mask(path.as_ref())
    }

    /// 画像ファイルを分割してマスクを作ります。`LoadDivMask`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::create_div_mask`]と同じです。ファイルを読み込めないときは、[`Dx::create_graph_image_to_file`]と同じエラーを返します。
    #[doc(alias = "LoadDivMaskWithStrLen")]
    pub fn load_div_mask(
        &self,
        path: impl AsRef<std::path::Path>,
        division: &GraphDivision,
    ) -> Result<Vec<Mask>, Error> {
        self.create_div_mask(path.as_ref(), division)
    }

    /// `source`の画像からマスクを作ります。`CreateMaskFromMem`に当たります。
    ///
    /// `source`には、画像ファイルの内容やイメージなどを渡します。[`GraphSource`]に一覧があります。
    ///
    /// # Errors
    ///
    /// - `source`が画素を用意できないとき: その原因を表すエラー
    /// - 圧縮形式がBC7のとき: [`ImageError::UnsupportedFormat`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    #[doc(alias = "CreateMaskFromMem")]
    pub fn create_mask(&self, source: &(impl GraphSource + ?Sized)) -> Result<Mask, Error> {
        whole_mask(&self.mask_source(source)?)
    }

    /// `source`の画像を分割してマスクを作ります。`CreateDivMaskFromMem`に当たります。
    ///
    /// 返すマスクの順序は、[`GraphDivision`]の番号の順です。
    /// 小数の範囲で分割したときは、それぞれの範囲の位置と大きさの小数を切り捨てます。
    ///
    /// # Errors
    ///
    /// - `division`が[`Dx::create_div_graph`]で使えない値のとき: [`CoreError::InvalidArgument`]
    /// - 使う範囲が画像からはみ出すとき: [`ImageError::InvalidRect`]
    /// - ほかは、[`Dx::create_mask`]と同じです。
    #[doc(alias = "CreateDivMaskFromMem")]
    pub fn create_div_mask(
        &self,
        source: &(impl GraphSource + ?Sized),
        division: &GraphDivision,
    ) -> Result<Vec<Mask>, Error> {
        self.enter();
        division.check()?;
        divided_masks(&self.mask_source(source)?, division)
    }

    fn mask_source(&self, source: &(impl GraphSource + ?Sized)) -> Result<BaseImage, Error> {
        self.enter();
        let data = source.graph_data(self, &mask_options())?;
        self.enter();
        data.image.into_base_image().map_err(image_error)
    }
}

/// マスク画面の関数です。
///
/// マスク画面は、描画先に重なる、1画素が1バイトの画面です。[`Dx::create_mask_screen`]で作ると、
/// その後に描くものは、マスク画面の値が0の画素だけに描かれます。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx, graph: &dxrust::Graph) -> Result<(), dxrust::Error> {
/// use dxrust::{Mask, MaskTransMode, get_color};
///
/// let mut circle = Mask::new(200, 200)?;
/// circle.data_mut().fill(255);
/// circle.base_image_mut().draw_circle(100, 100, 100, get_color(0, 0, 0), true);
///
/// // 円の内側だけに画像を描く。
/// dx.create_mask_screen()?;
/// dx.fill_mask_screen(true)?;
/// dx.draw_mask(220, 140, &circle, MaskTransMode::None)?;
/// dx.draw_graph(0, 0, graph, false)?;
/// // マスクを使わずに描く。
/// dx.set_use_mask_screen_flag(false)?;
/// # Ok(())
/// # }
/// ```
///
/// - マスクは、図形、画像、文字列、3D描画のどれにも働きます。[`Dx::clear_draw_screen`]、フィルター、画素の転送、
///   ログの表示には働きません。[`Dx::shadow_map_draw`]でシャドウマップに描く間も働きません。
/// - Zバッファには、マスクによらず書き込みます。
/// - 利用者のシェーダーか[`ModelDrawMode::NormalDepth`](crate::ModelDrawMode::NormalDepth)で描くときは、
///   [`Dx::set_render_target_to_shader`]で設定した2つ目以降の描画先には働きません。
/// - マスク画面は1つだけで、どの描画先でも、左上を合わせて使います。描画先の大きさに合わせて広がります。
///   描画先を替えても、値は変わりません。
/// - マルチサンプルの描画先では、マスクを使って描いた画素のサンプルが、すべて同じ色になります。
///
/// # Errors
///
/// 描画を使わない設定では、[`GraphicsError::Disabled`]を返します。
/// ほかの関数も、先に呼んだ描画の失敗を[`Error::Graphics`]で返すことがあります。
impl Dx {
    /// マスク画面を作り、マスクを使う設定にします。`CreateMaskScreen`に当たります。
    ///
    /// 作った直後の値はすべて0で、描く範囲を制限しません。すでにあれば、値を変えずに、使う設定にします。
    ///
    /// # Errors
    ///
    /// メモリが足りないときは、[`ImageError::OutOfMemory`]を返します。
    pub fn create_mask_screen(&self) -> Result<(), Error> {
        let graphics = self.enter().graphics.get()?;
        graphics.update_mask(|state| {
            if state.screen.is_none() {
                let size = graphics.main.borrow().size();
                state.screen = Some(MaskScreen::new(size).map_err(image_error)?);
            }
            state.enabled = true;
            Ok(())
        })
    }

    /// マスク画面を削除し、マスクを使わない設定にします。`DeleteMaskScreen`に当たります。
    ///
    /// [`Dx::set_mask_reverse_effect_flag`]、[`Dx::set_mask_screen_graph`]、[`Dx::set_mask_screen_graph_use_channel`]の
    /// 設定は残ります。マスク画面がなければ、何もしません。
    pub fn delete_mask_screen(&self) -> Result<(), Error> {
        let graphics = self.enter().graphics.get()?;
        graphics.update_mask(|state| {
            state.screen = None;
            state.works = None;
            state.enabled = false;
            Ok(())
        })
    }

    /// マスクを使って描くかを設定します。`SetUseMaskScreenFlag`に当たります。
    ///
    /// [`Dx::create_mask_screen`]を呼ぶと`true`になります。`false`にしても、マスク画面とその値は残ります。
    /// マスク画面のメモリを解放するには、[`Dx::delete_mask_screen`]を使います。
    ///
    /// # Errors
    ///
    /// マスク画面がないときに`true`を渡すと、[`GraphicsError::MaskScreenNotCreated`]を返します。
    pub fn set_use_mask_screen_flag(&self, use_mask: bool) -> Result<(), Error> {
        let graphics = self.enter().graphics.get()?;
        graphics.update_mask(|state| {
            if use_mask && state.screen.is_none() {
                return Err(GraphicsError::MaskScreenNotCreated.into());
            }
            state.enabled = use_mask;
            Ok(())
        })
    }

    /// マスクを使って描く設定かを返します。`GetUseMaskScreenFlag`と`GetMaskUseFlag`に当たります。
    ///
    /// 描画を使わない設定では、`false`を返します。
    #[doc(alias = "GetMaskUseFlag")]
    pub fn use_mask_screen_flag(&self) -> bool {
        let state = &self.enter().graphics;
        state.get().map_or_else(
            |_| state.recovery.uses_mask(),
            |graphics| graphics.mask.borrow().enabled,
        )
    }

    /// マスクの効果を逆にするかを設定します。`SetMaskReverseEffectFlag`に当たります。既定値は`false`です。
    ///
    /// `false`なら値が0の画素だけに、`true`なら値が255の画素だけに描きます。
    /// [`Dx::set_mask_screen_graph`]の画像の効果も逆になります。
    pub fn set_mask_reverse_effect_flag(&self, reverse: bool) -> Result<(), Error> {
        let graphics = self.enter().graphics.get()?;
        graphics.update_mask(|state| {
            state.reverse = reverse;
            Ok(())
        })
    }

    /// マスク画面の代わりに、画像をマスクとして使います。`SetMaskScreenGraph`に当たります。
    ///
    /// `None`(既定値)なら、マスク画面を使います。画像を使うのも、マスクを使って描く設定
    /// ([`Dx::set_use_mask_screen_flag`])のときだけです。
    ///
    /// 画像の左上を描画先の左上に合わせ、拡大せずに使います。画像の外側は、最も近い端の画素とみなします。
    /// [`Dx::set_mask_screen_graph_use_channel`]で選んだ成分が0の画素には、普通に描きます。255の画素には描きません。
    /// 間の値では、描く前と、マスクを使わずに描いた後の色とアルファを、値の割合で混ぜます。
    /// 混ぜる処理は、図形、画像、文字などを1つ描くごとに行います。1回の関数の呼び出しで描いたポリゴンは、
    /// 重なっていても、まとめて1回だけ混ぜます。
    ///
    /// 画像を描画先にして内容を変えると、後から描くものに反映します。描画先にしている間は、マスクとして使えません。
    /// その間にマスクを使って描くと、[`GraphicsError::DrawScreenInUse`]を返します。
    ///
    /// # Errors
    ///
    /// - キューブマップのとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    pub fn set_mask_screen_graph(&self, graph: Option<&Graph>) -> Result<(), Error> {
        let inner = self.enter();
        if let Some(graph) = graph {
            graph.get(inner)?.texture.check_not_cube_map()?;
        }
        let graphics = inner.graphics.get()?;
        let old = graphics
            .update_mask(|state| Ok(std::mem::replace(&mut state.graph, graph.cloned())))?;
        // 画像の破棄は、利用者の作成元を破棄することがあるため、借用を終えてから行う。
        drop(old);
        Ok(())
    }

    /// [`Dx::set_mask_screen_graph`]の画像の、どの成分を使うかを設定します。`SetMaskScreenGraphUseChannel`に当たります。
    ///
    /// 既定値は[`MaskChannel::Alpha`]です。
    pub fn set_mask_screen_graph_use_channel(&self, channel: MaskChannel) -> Result<(), Error> {
        let graphics = self.enter().graphics.get()?;
        graphics.update_mask(|state| {
            state.channel = channel;
            Ok(())
        })
    }

    /// マスク画面の全体を、`true`なら255に、`false`なら0にします。`FillMaskScreen`に当たります。
    ///
    /// 描く範囲([`Dx::set_draw_area`])によりません。後から大きい描画先に替えて広がる部分も、同じ値になります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_mask`]と同じです。
    pub fn fill_mask_screen(&self, flag: bool) -> Result<(), Error> {
        let value = mask_value(flag);
        let graphics = self.enter().graphics.get()?;
        graphics.write_mask_screen(
            |_| Rect::default(),
            |screen, _| {
                screen.background = value;
                let whole = screen.mask.base_image().rect();
                screen.write(whole, |_, row| row.fill(value));
                Ok(())
            },
        )
    }

    /// マスク画面に、左上を`(x, y)`に合わせてマスクを描きます。`DrawMask`と`DrawMaskToDirectData`に当たります。
    ///
    /// 描く範囲([`Dx::set_draw_area`])の外は変わりません。ほかの描画の設定は使いません。
    ///
    /// # Errors
    ///
    /// - マスク画面がないとき: [`GraphicsError::MaskScreenNotCreated`]
    /// - [`Dx::shadow_map_draw`]でシャドウマップに描いているとき: [`GraphicsError::ShadowMapDrawing`]
    /// - 描画先の大きさに広げるメモリが足りないとき: [`Error::Graphics`]
    #[doc(alias = "DrawMaskToDirectData")]
    pub fn draw_mask(
        &self,
        x: i32,
        y: i32,
        mask: &Mask,
        trans_mode: MaskTransMode,
    ) -> Result<(), Error> {
        self.write_mask_screen(|screen, area| {
            screen.draw(area, (x, y), mask, trans_mode);
            Ok(())
        })
    }

    /// マスク画面の`rect`に、左上から同じマスクを並べて描きます。`DrawFillMask`と`DrawFillMaskToDirectData`に当たります。
    ///
    /// 透過せずに上書きします。`rect`が空なら、何もしません。描く範囲([`Dx::set_draw_area`])の外は変わりません。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_mask`]と同じです。
    #[doc(alias = "DrawFillMaskToDirectData")]
    pub fn draw_fill_mask(&self, rect: Rect, mask: &Mask) -> Result<(), Error> {
        self.write_mask_screen(|screen, area| {
            screen.draw_fill(area, rect, mask);
            Ok(())
        })
    }

    /// マスク画面の`rect`の値を、マスクとして取り出します。`GetMaskScreenData`に当たります。
    ///
    /// 描く範囲([`Dx::set_draw_area`])によりません。
    ///
    /// # Errors
    ///
    /// - `rect`が空か、現在の描画先からはみ出すとき: [`ImageError::InvalidRect`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - ほかは、[`Dx::draw_mask`]と同じです。
    #[doc(alias = "GetMaskScreenData")]
    pub fn mask_screen_data(&self, rect: Rect) -> Result<Mask, Error> {
        let graphics = self.enter().graphics.get()?;
        let whole = |(width, height): (u32, u32)| Rect::new(0, 0, width as i32, height as i32);
        graphics.write_mask_screen(whole, |screen, whole| {
            if !whole.contains_rect(rect) {
                return Err(image_error(ImageError::InvalidRect(rect)));
            }
            let mut mask = Mask::new(rect.width(), rect.height()).map_err(image_error)?;
            let rows = mask.data.chunks_exact_mut(rect.width() as usize);
            for (row, y) in rows.zip(rect.top as usize..) {
                let source = screen.mask.row(rect.left as usize, y);
                row.copy_from_slice(&source[..row.len()]);
            }
            Ok(mask)
        })
    }

    /// マスク画面と、設定された描く範囲を、`write`に渡す。
    pub(crate) fn write_mask_screen<R>(
        &self,
        write: impl FnOnce(&mut MaskScreen, Rect) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let inner = self.enter();
        let setting = inner.graphics.draw_setting();
        let graphics = inner.graphics.get()?;
        graphics.write_mask_screen(|size| setting.area_in(size), write)
    }
}
