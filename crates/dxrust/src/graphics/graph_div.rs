//! 画像の一部を使う画像の作成と、画像の分割。

use std::{path::Path, rc::Rc};

use dxrust_core::{Error as CoreError, ImageError, TextureFormat};

use super::{
    Graphics,
    contents::{copy_data, keep_source},
    graph::{Graph, GraphArea, GraphResource, GraphTexture, image_error},
    graph_create::surfaces_for,
    graph_options::GraphOptions,
    graph_source::{GraphData, GraphSource},
    surfaces::Surfaces,
};
use crate::{Dx, Error, Rect, app::Inner};

/// 計算の誤差とみなす、画像からはみ出す長さ。原典が小数の端数を無視する長さと同じ。
const EPSILON: f64 = 0.01;

/// 画像を同じ大きさに分割する方法です。`LoadDivGraph`の、枚数と大きさの引数に当たります。
///
/// 左上から右へ、右端まで来たら次の段へ、順に番号を付けます。
///
/// ```
/// use dxrust::GraphDivision;
///
/// // 32×48の画像を、横に4個、縦に2個並べた画像の、最初の7個を使う。
/// let division = GraphDivision::new(7, 4, 2, 32, 48);
/// // 間に1画素のすき間がある場合。
/// let division = division.stride(33, 49);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GraphDivision {
    all_num: u32,
    x_num: u32,
    y_num: u32,
    size: (f32, f32),
    stride: (f32, f32),
}

impl GraphDivision {
    /// 分割した画像の総数、横の数、縦の数、1つの幅、1つの高さから作ります。
    pub const fn new(all_num: u32, x_num: u32, y_num: u32, x_size: u32, y_size: u32) -> Self {
        Self::new_f(all_num, x_num, y_num, x_size as f32, y_size as f32)
    }

    /// 大きさを小数で指定して作ります。`LoadDivGraphF`などの引数に当たります。
    ///
    /// 計算の誤差のため、分割した部分が画像の右端か下端を超えても、0.01画素までは端に合わせます。
    #[doc(alias = "LoadDivGraphF")]
    #[doc(alias = "LoadDivGraphFWithStrLen")]
    #[doc(alias = "LoadDivBmpToGraphF")]
    #[doc(alias = "LoadDivBmpToGraphFWithStrLen")]
    #[doc(alias = "CreateDivGraphF")]
    #[doc(alias = "CreateDivGraphFFromMem")]
    #[doc(alias = "CreateDivGraphFFromBmp")]
    #[doc(alias = "CreateDivGraphFFromGraphImage")]
    #[doc(alias = "CreateDivGraphFFromGraphImage2")]
    #[doc(alias = "CreateDivGraphFFromBaseImage")]
    #[doc(alias = "CreateDivGraphFFromSoftImage")]
    #[doc(alias = "ReloadDivGraphF")]
    #[doc(alias = "ReloadDivGraphFWithStrLen")]
    #[doc(alias = "ReCreateDivGraphFFromMem")]
    #[doc(alias = "ReCreateDivGraphFFromBmp")]
    #[doc(alias = "ReCreateDivGraphFFromGraphImage")]
    #[doc(alias = "ReCreateDivGraphFFromGraphImage2")]
    #[doc(alias = "ReCreateDivGraphFFromBaseImage")]
    #[doc(alias = "ReCreateDivGraphFFromSoftImage")]
    #[doc(alias = "BltBmpOrGraphImageToDivGraphF")]
    pub const fn new_f(all_num: u32, x_num: u32, y_num: u32, x_size: f32, y_size: f32) -> Self {
        Self {
            all_num,
            x_num,
            y_num,
            size: (x_size, y_size),
            stride: (0.0, 0.0),
        }
    }

    /// 隣の画像までの間隔を指定します。`XStride`と`YStride`の引数に当たります。
    ///
    /// 間隔は、左上の角から、隣の画像の左上の角までの長さです。0なら、画像の大きさと同じにします。
    #[must_use]
    pub const fn stride(self, x: u32, y: u32) -> Self {
        self.stride_f(x as f32, y as f32)
    }

    /// 隣の画像までの間隔を、小数で指定します。
    #[must_use]
    pub const fn stride_f(self, x: f32, y: f32) -> Self {
        Self {
            stride: (x, y),
            ..self
        }
    }

    pub(super) fn check(&self) -> Result<(), CoreError> {
        let error = |reason| Err(CoreError::invalid_argument("division", reason));
        let size = [self.size.0, self.size.1];
        let stride = [self.stride.0, self.stride.1];
        if self.all_num == 0 {
            error("総数は1以上にしてください")
        } else if u64::from(self.x_num) * u64::from(self.y_num) < self.all_num.into() {
            error("横と縦の数の積は、総数以上にしてください")
        } else if !size.iter().all(|size| size.is_finite() && *size >= 1.0) {
            error("大きさは1以上にしてください")
        } else if !stride
            .iter()
            .all(|stride| stride.is_finite() && *stride >= 0.0)
        {
            error("間隔は0以上にしてください")
        } else {
            Ok(())
        }
    }

    /// `width`×`height`の画像の、分割した範囲。先に`check`で確かめておく。
    /// `reverse`なら、画像の左右を反転した後の範囲にする。`width`と`height`は、`i32`の範囲でなければならない。
    pub(super) fn areas(
        &self,
        width: u32,
        height: u32,
        reverse: bool,
    ) -> Result<Vec<GraphArea>, ImageError> {
        let size = (f64::from(self.size.0), f64::from(self.size.1));
        let or_size = |stride: f32, size: f64| {
            if stride == 0.0 { size } else { stride.into() }
        };
        let stride = (
            or_size(self.stride.0, size.0),
            or_size(self.stride.1, size.1),
        );
        let parent = (f64::from(width), f64::from(height));
        let parent_pixels = Rect::new(0, 0, width as i32, height as i32);
        let mut areas = Vec::new();
        for index in 0..self.all_num {
            let position = (
                f64::from(index % self.x_num) * stride.0,
                f64::from(index / self.x_num) * stride.1,
            );
            let mut area = area_in(parent, parent_pixels, position, size)
                .ok_or_else(|| ImageError::InvalidRect(outer_rect(position, size)))?;
            if reverse {
                area.x = (parent.0 - f64::from(area.x) - f64::from(area.width)).max(0.0) as f32;
                let pixels = area.pixels;
                let right = width as i32 - pixels.left;
                area.pixels = Rect::new(
                    right - pixels.width() as i32,
                    pixels.top,
                    right,
                    pixels.bottom,
                );
            }
            if areas.len() == areas.capacity() {
                areas.try_reserve(1).map_err(|_| ImageError::OutOfMemory {
                    bytes: (areas.len() + 1).saturating_mul(size_of::<GraphArea>()),
                })?;
            }
            areas.push(area);
        }
        Ok(areas)
    }
}

/// 大きさが`parent`で、画素の範囲が`pixels`の画像の、`position`から`size`の範囲。はみ出していれば`None`を返す。
///
/// 小数の範囲の位置は`parent`の左上から数え、画素の範囲の位置は`pixels`と同じ座標で表す。
fn area_in(
    parent: (f64, f64),
    pixels: Rect,
    position: (f64, f64),
    size: (f64, f64),
) -> Option<GraphArea> {
    let clip = |parent: f64, position: f64, size: f64| {
        let inside = position >= 0.0 && size >= 1.0 && position + size <= parent + EPSILON;
        inside.then(|| size.min(parent - position) as f32)
    };
    let width = clip(parent.0, position.0, size.0)?;
    let height = clip(parent.1, position.1, size.1)?;
    let (left, right) = pixel_range(pixels.left, pixels.right, position.0, size.0);
    let (top, bottom) = pixel_range(pixels.top, pixels.bottom, position.1, size.1);
    Some(GraphArea {
        x: position.0 as f32,
        y: position.1 as f32,
        width,
        height,
        pixels: Rect::new(left, top, right, bottom),
    })
}

/// `start`から`end`までの画素のうち、`start`から数えて`position`から`size`の範囲。
/// `start`は0以上で、`start`と`end`の間と、`size`は、1以上でなければならない。
///
/// 位置と大きさの小数を切り捨てる。端の誤差や丸めの誤差があっても、`end`を超えないようにする。
fn pixel_range(start: i32, end: i32, position: f64, size: f64) -> (i32, i32) {
    let limit = end - start;
    let size = (size as i32).min(limit);
    // `f32`の間隔を何倍かした位置が、整数よりわずかに小さくなったときは、`f32`に丸めて整数に戻す。
    let position = if position.fract() == 0.0 {
        position as i32
    } else {
        position as f32 as i32
    };
    let start = start + position.clamp(0, limit - size);
    (start, start + size)
}

/// 小数の範囲を含む、最も小さい矩形。エラーの説明に使う。
fn outer_rect((x, y): (f64, f64), (width, height): (f64, f64)) -> Rect {
    Rect::new(
        x.floor() as i32,
        y.floor() as i32,
        (x + width).ceil() as i32,
        (y + height).ceil() as i32,
    )
}

/// 画像の分割の関数です。
///
/// 描画を使わない設定では、[`GraphicsError::Disabled`](crate::GraphicsError::Disabled)を返します。
/// 終了した[`Dx`]や別の[`Dx`]で作った[`Graph`]を渡すと、[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// 画像の一部だけを使う画像を作ります。`DerivationGraph`に当たります。
    ///
    /// 画素は複製せず、同じテクスチャを使います。どちらかの内容を変えると、重なる部分も変わります。
    /// 元の画像を先に破棄しても使えます。`rect`の座標は、`graph`の左上が(0, 0)です。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::Rect;
    ///
    /// let atlas = dx.load_graph("atlas.png")?;
    /// let button = dx.derivation_graph(&atlas, Rect::new(64, 0, 128, 32))?;
    /// dx.draw_graph(10, 10, &button, true)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - `rect`が空か、画像からはみ出すとき: [`ImageError::InvalidRect`]
    /// - キューブマップのとき: [`CoreError::InvalidArgument`]
    #[doc(alias = "DerivationGraph")]
    pub fn derivation_graph(&self, graph: &Graph, rect: Rect) -> Result<Graph, Error> {
        let position = (f64::from(rect.left), f64::from(rect.top));
        let size = (
            f64::from(rect.right) - position.0,
            f64::from(rect.bottom) - position.1,
        );
        self.derivation(graph, position, size, || {
            image_error(ImageError::InvalidRect(rect))
        })
    }

    /// 位置と大きさを小数で指定して、画像の一部だけを使う画像を作ります。`DerivationGraphF`に当たります。
    ///
    /// 描くときは、小数の範囲をそのまま使います。画素を読み書きする関数では、位置と大きさの小数を切り捨てます。
    /// 切り捨てた位置は、`graph`の画素を読み書きする範囲の左上から数えます。
    /// 計算の誤差のため、右端か下端を超えても、0.01画素までは端に合わせます。
    ///
    /// # Errors
    ///
    /// - 値が有限でないとき、幅か高さが1より小さいとき、範囲が画像からはみ出すとき、キューブマップのとき:
    ///   [`CoreError::InvalidArgument`]
    #[doc(alias = "DerivationGraphF")]
    pub fn derivation_graph_f(
        &self,
        graph: &Graph,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> Result<Graph, Error> {
        let position = (f64::from(x), f64::from(y));
        let size = (f64::from(width), f64::from(height));
        self.derivation(graph, position, size, || {
            let reason = "幅と高さが1以上の、画像の内側の範囲にしてください";
            CoreError::invalid_argument("x, y, width, height", reason).into()
        })
    }

    fn derivation(
        &self,
        graph: &Graph,
        position: (f64, f64),
        size: (f64, f64),
        error: impl FnOnce() -> Error,
    ) -> Result<Graph, Error> {
        let inner = self.enter();
        let resource = graph.get(inner)?;
        inner.graphics.get()?;
        if resource.texture.cube_map {
            let reason = "キューブマップは分割できません";
            return Err(CoreError::invalid_argument("graph", reason).into());
        }
        let parent = resource.area;
        let parent_size = (parent.width.into(), parent.height.into());
        let area = area_in(parent_size, parent.pixels, position, size).ok_or_else(error)?;
        let area = GraphArea {
            x: parent.x + area.x,
            y: parent.y + area.y,
            ..area
        };
        let file_path = resource.file_path.borrow().clone();
        Ok(Graph::new(
            inner,
            Rc::clone(&resource.texture),
            area,
            file_path,
        ))
    }

    /// 画像ファイルを読み込み、分割した画像を作ります。`LoadDivGraph`に当たります。
    ///
    /// ほかの作成元を使うときと、作成の設定を変えるときは、[`Dx::create_div_graph`]を使います。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::GraphDivision;
    ///
    /// // 横に4個、縦に3個並んだ、32×32の画像。
    /// let walk = dx.load_div_graph("walk.png", &GraphDivision::new(12, 4, 3, 32, 32))?;
    /// dx.draw_graph(0, 0, &walk[5], true)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Dx::create_div_graph`]と同じです。
    #[doc(alias = "LoadDivGraph")]
    #[doc(alias = "LoadDivGraphWithStrLen")]
    #[doc(alias = "LoadDivBmpToGraph")]
    #[doc(alias = "LoadDivBmpToGraphWithStrLen")]
    pub fn load_div_graph(
        &self,
        path: impl AsRef<Path>,
        division: &GraphDivision,
    ) -> Result<Vec<Graph>, Error> {
        self.create_div_graph(path.as_ref(), division, &GraphOptions::default())
    }

    /// `source`から、分割した画像を作ります。`CreateDivGraphFromMem`や`CreateDivGraphFromSoftImage`などに当たります。
    ///
    /// 返す画像の順序は、[`GraphDivision`]の番号の順です。すべての画像が、1つのテクスチャの一部を使います。
    /// [`GraphOptions::reverse`]が`true`なら、それぞれの画像の左右を反転します。番号と絵柄の対応は変わりません。
    /// 小数の範囲で分割したときは、反転する前に切り捨てた範囲を反転したものが、画素を読み書きする範囲になります。
    ///
    /// # Errors
    ///
    /// - 総数が0のとき、横と縦の数の積が総数より小さいとき、大きさが1より小さいか有限でないとき、間隔が負か有限でないとき、
    ///   [`GraphOptions::cube_map`]が`true`のとき: [`CoreError::InvalidArgument`]。`source`は読みません。
    /// - 使う範囲が画像からはみ出すとき: [`ImageError::InvalidRect`]
    /// - ほかは、[`Dx::create_graph`]と同じです。
    #[doc(alias = "CreateDivGraph")]
    #[doc(alias = "CreateDivGraphFromMem")]
    #[doc(alias = "CreateDivGraphFromBmp")]
    #[doc(alias = "CreateDivGraphFromGraphImage")]
    #[doc(alias = "CreateDivGraphFromGraphImage2")]
    #[doc(alias = "CreateDivGraphFromBaseImage")]
    #[doc(alias = "CreateDivGraphFromSoftImage")]
    pub fn create_div_graph(
        &self,
        source: &(impl GraphSource + ?Sized),
        division: &GraphDivision,
        options: &GraphOptions,
    ) -> Result<Vec<Graph>, Error> {
        self.enter().graphics.get()?;
        check_create_div(division, options)?;
        let mut data = source.graph_data(self, options)?;
        let areas = division
            .areas(data.image.width(), data.image.height(), options.reverse)
            .map_err(image_error)?;
        let kept = keep_source(self, source, &data, options)?;
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        let file_path: Option<Rc<Path>> = data.file_path.take().map(Rc::from);
        let texture = GraphTexture::from_data(&graphics, data, options)?;
        texture.set_source(kept, options);
        divided_graphs(inner, texture, areas, file_path.as_ref())
    }

    /// 分割した画像の内容を、`source`の画像に置き換えます。`ReloadDivGraph`や`ReCreateDivGraphFromMem`などに当たります。
    ///
    /// `source`を`division`に従って分割し、`graphs`の同じ番号の画像に転送します。
    /// `graphs`は、[`Dx::create_div_graph`]で作った画像でも、別々に作った画像でもかまいません。
    /// 1つのテクスチャを`division`のとおりに分けた画像で、`source`がそのテクスチャと同じ大きさなら、
    /// 分割した範囲の間のすき間も含めて、テクスチャの全体を置き換えます。
    /// ほかの場合に小数の範囲で分割すると、それぞれの範囲の位置と大きさの小数を切り捨てて転送します。
    ///
    /// `options`の使い方、ミップマップ、[`Dx::graph_file_path`]の扱いは、[`Dx::re_create_graph`]と同じです。
    ///
    /// # Errors
    ///
    /// どの場合も、画像は変わりません。
    ///
    /// - `division`が[`Dx::create_div_graph`]で使えない値のとき: [`CoreError::InvalidArgument`]
    /// - `graphs`の数が総数と違うとき、大きさが`division`と違う画像があるとき、キューブマップがあるとき:
    ///   [`CoreError::InvalidArgument`]
    /// - 使う範囲が`source`からはみ出すとき: [`ImageError::InvalidRect`]
    /// - 圧縮形式の画像があり、テクスチャの全体を同じ形式の画像に置き換えられないとき: [`ImageError::UnsupportedFormat`]
    /// - ほかは、[`Dx::re_create_graph`]と同じです。
    #[doc(alias = "ReloadDivGraph")]
    #[doc(alias = "ReloadDivGraphWithStrLen")]
    #[doc(alias = "ReCreateDivGraphFromMem")]
    #[doc(alias = "ReCreateDivGraphFromBmp")]
    #[doc(alias = "ReCreateDivGraphFromGraphImage")]
    #[doc(alias = "ReCreateDivGraphFromGraphImage2")]
    #[doc(alias = "ReCreateDivGraphFromBaseImage")]
    #[doc(alias = "ReCreateDivGraphFromSoftImage")]
    #[doc(alias = "BltBmpToDivGraph")]
    #[doc(alias = "BltBmpOrGraphImageToDivGraph")]
    pub fn re_create_div_graph(
        &self,
        graphs: &[Graph],
        source: &(impl GraphSource + ?Sized),
        division: &GraphDivision,
        options: &GraphOptions,
    ) -> Result<(), Error> {
        self.enter().graphics.get()?;
        let target = self.div_target(graphs, division)?;
        let mut data = source.graph_data(self, options)?;
        data.check_alpha_mask()?;
        let sheet = target.sheet(division, &data, options)?;
        let file_path = data.file_path.take().map(Rc::from);
        let kept = (sheet.is_whole)
            .then(|| keep_source(self, source, &data, options))
            .transpose()?;
        let surfaces = target.surfaces(&sheet, data, options)?;
        self.write_div_graphs(graphs, &sheet.areas, &surfaces, kept, file_path, options)
    }

    /// 内容を置き換える画像を調べる。
    pub(super) fn div_target(
        &self,
        graphs: &[Graph],
        division: &GraphDivision,
    ) -> Result<DivTarget, Error> {
        let error = |reason| Err(CoreError::invalid_argument("graphs", reason).into());
        let inner = self.enter();
        division.check()?;
        if graphs.len() != division.all_num as usize {
            return error("分割の総数と同じ数の画像が必要です");
        }
        let resources = graphs
            .iter()
            .map(|graph| graph.get(inner))
            .collect::<Result<Vec<_>, _>>()?;
        if resources.iter().any(|resource| resource.texture.cube_map) {
            return error("キューブマップは使えません");
        }
        let shared = resources.first().map(|resource| &resource.texture);
        let shared = shared.filter(|texture| {
            (resources.iter()).all(|resource| Rc::ptr_eq(&resource.texture, texture))
        });
        Ok(DivTarget {
            cells: resources
                .iter()
                .map(|resource| (resource.area, resource.texture.format))
                .collect(),
            shared_size: shared.map(|texture| (texture.width, texture.height)),
        })
    }

    /// `div_target`で調べた画像に、`surfaces`を書き込む。`kept`は、テクスチャの全体を置き換えるときの作成元。
    pub(super) fn write_div_graphs(
        &self,
        graphs: &[Graph],
        areas: &[GraphArea],
        surfaces: &DivSurfaces,
        kept: Option<Rc<dyn GraphSource>>,
        file_path: Option<Rc<Path>>,
        options: &GraphOptions,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let resources = graphs
            .iter()
            .map(|graph| graph.get(inner))
            .collect::<Result<Vec<_>, _>>()?;
        let graphics = inner.graphics.get()?;
        // これらのテクスチャを使う、先に呼ばれた描画を済ませる。
        graphics.render_vertex()?;
        match surfaces {
            DivSurfaces::Whole(surfaces) => {
                let texture = &resources[0].texture;
                if texture.transfer(&graphics, surfaces, (0, 0), texture.rect())? {
                    texture.finish(&graphics)?;
                }
                if let Some(kept) = kept {
                    texture.set_source(kept, options);
                }
            }
            DivSurfaces::Cells(converted) => {
                write_cells(&graphics, &resources, areas, converted)?;
            }
        }
        for resource in resources {
            resource.file_path.replace(file_path.clone());
        }
        Ok(())
    }
}

/// 分割した画像を作る引数を調べる。
pub(super) fn check_create_div(
    division: &GraphDivision,
    options: &GraphOptions,
) -> Result<(), Error> {
    division.check()?;
    if options.cube_map {
        let reason = "キューブマップは分割できません";
        return Err(CoreError::invalid_argument("options", reason).into());
    }
    Ok(())
}

/// `texture`の`areas`の部分を使う画像を作る。
pub(super) fn divided_graphs(
    inner: &Inner,
    texture: GraphTexture,
    areas: Vec<GraphArea>,
    file_path: Option<&Rc<Path>>,
) -> Result<Vec<Graph>, Error> {
    let mut graphs = Vec::new();
    graphs.try_reserve_exact(areas.len()).map_err(|_| {
        image_error(ImageError::OutOfMemory {
            bytes: areas.len().saturating_mul(size_of::<Graph>()),
        })
    })?;
    let texture = Rc::new(texture);
    graphs.extend(
        areas
            .into_iter()
            .map(|area| Graph::new(inner, Rc::clone(&texture), area, file_path.cloned())),
    );
    Ok(graphs)
}

/// 内容を置き換える、分割した画像の情報。デバイスを使わずに画素を用意するために写しておく。
pub(super) struct DivTarget {
    /// 画像ごとの、テクスチャの範囲と形式。
    cells: Vec<(GraphArea, TextureFormat)>,
    /// すべての画像が同じテクスチャを使うときの、その大きさ。
    shared_size: Option<(u32, u32)>,
}

/// 作成元の画像の、分割した範囲。
pub(super) struct DivSheet {
    pub(super) areas: Vec<GraphArea>,
    /// 分割した画像が、作成元と同じ大きさのテクスチャの、同じ範囲を使うか。このときは、テクスチャの全体を置き換える。
    pub(super) is_whole: bool,
}

/// 分割した画像に書き込む画素。
pub(super) enum DivSurfaces {
    /// テクスチャの全体を置き換える画素。
    Whole(Surfaces),
    /// 画像ごとに書き込むための、作成元の全体の画素。テクスチャの形式ごとに1つずつある。
    Cells(Vec<(TextureFormat, Surfaces)>),
}

impl DivTarget {
    /// `data`の画像を分割した範囲を求め、大きさを確かめる。
    pub(super) fn sheet(
        &self,
        division: &GraphDivision,
        data: &GraphData,
        options: &GraphOptions,
    ) -> Result<DivSheet, Error> {
        let size = (data.image.width(), data.image.height());
        let areas = division
            .areas(size.0, size.1, options.reverse)
            .map_err(image_error)?;
        let pixels_size = |area: &GraphArea| (area.pixels.width(), area.pixels.height());
        let mut pairs = self.cells.iter().zip(&areas);
        if !pairs.all(|((cell, _), area)| pixels_size(cell) == pixels_size(area)) {
            let reason = "分割の大きさと同じ大きさの画像が必要です";
            return Err(CoreError::invalid_argument("graphs", reason).into());
        }
        let is_whole = self.shared_size == Some(size)
            && (self.cells.iter().zip(&areas)).all(|((cell, _), area)| cell == area);
        Ok(DivSheet { areas, is_whole })
    }

    pub(super) fn surfaces(
        &self,
        sheet: &DivSheet,
        data: GraphData,
        options: &GraphOptions,
    ) -> Result<DivSurfaces, Error> {
        if sheet.is_whole {
            let (_, format) = self.cells[0];
            return Ok(DivSurfaces::Whole(surfaces_for(
                format, false, data, options,
            )?));
        }
        let mut converted: Vec<(TextureFormat, Surfaces)> = vec![];
        for &(_, format) in &self.cells {
            if converted.iter().any(|(other, _)| *other == format) {
                continue;
            }
            if let TextureFormat::Compressed(_) = format {
                return Err(image_error(ImageError::UnsupportedFormat));
            }
            let copy = copy_data(&data).map_err(image_error)?;
            converted.push((format, surfaces_for(format, false, copy, options)?));
        }
        Ok(DivSurfaces::Cells(converted))
    }
}

/// 作成元の`areas`の画素を、それぞれの画像に書き込む。
fn write_cells(
    graphics: &Graphics,
    resources: &[&GraphResource],
    areas: &[GraphArea],
    converted: &[(TextureFormat, Surfaces)],
) -> Result<(), Error> {
    // `DivTarget::surfaces`が、すべての形式を用意している。
    let cells: Vec<_> = resources
        .iter()
        .zip(areas)
        .filter_map(|(resource, area)| {
            let (_, surfaces) =
                (converted.iter()).find(|(format, _)| *format == resource.texture.format)?;
            let position = (area.pixels.left as u32, area.pixels.top as u32);
            Some((resource, surfaces, position))
        })
        .collect();
    // 失敗しうるため、画像を変える前に記録する。
    for &(resource, surfaces, position) in &cells {
        (resource.texture)
            .record_part(surfaces, position, resource.area.pixels)
            .map_err(image_error)?;
    }
    let mut unfinished: Vec<&Rc<GraphTexture>> = vec![];
    for (resource, surfaces, position) in cells {
        let texture = &resource.texture;
        if texture.transfer(graphics, surfaces, position, resource.area.pixels)?
            && !unfinished.iter().any(|other| Rc::ptr_eq(other, texture))
        {
            unfinished.push(texture);
        }
    }
    for texture in unfinished {
        texture.finish(graphics)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{GraphDivision, pixel_range};

    #[test]
    fn 画素の範囲は外側の範囲から出ない() {
        for (start, end, position, size, expected) in [
            (0, 8, 0.0, 8.0, (0, 8)),
            (0, 8, 2.9, 3.9, (2, 5)),
            (3, 8, 1.5, 2.0, (4, 6)),
            // 端の誤差。
            (0, 8, 7.009, 1.0, (7, 8)),
            (0, 2, 0.0, 3.0, (0, 2)),
            // 左にも右にもはみ出さない。
            (5, 8, 9.0, 2.0, (6, 8)),
            (5, 8, 0.0, 9.0, (5, 8)),
            // 5.6を`f32`に丸めてから5倍した値は、28よりわずかに小さい。
            (0, 40, f64::from(5.6_f32) * 5.0, 4.0, (28, 32)),
            // `f32`では表せない整数。
            (0, 16_777_228, 16_777_227.0, 1.0, (16_777_227, 16_777_228)),
            (0, i32::MAX, 2_147_483_646.0, 1.0, (i32::MAX - 1, i32::MAX)),
        ] {
            let actual = pixel_range(start, end, position, size);
            assert_eq!(actual, expected, "{start}..{end}, {position}, {size}");
        }
    }

    #[test]
    fn 最も大きい画像を分割する() {
        let width = i32::MAX as u32;
        let division = GraphDivision::new(663, 663, 1, 1, 1).stride(3_243_933, 0);
        for reverse in [false, true] {
            let areas = division.areas(width, 1, reverse).unwrap();
            for (i, area) in (0..).zip(&areas) {
                let left = i * 3_243_933;
                let left = if reverse { i32::MAX - 1 - left } else { left };
                assert_eq!((area.pixels.left, area.pixels.right), (left, left + 1));
            }
        }
        // 1画素だけはみ出す。
        assert!(division.areas(width - 1, 1, false).is_err());
    }
}
