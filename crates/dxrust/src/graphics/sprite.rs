//! 画像を変形して描く関数。

mod quad;

use std::{path::Path, rc::Rc};

use dxrust_core::{ColorU8, Error as CoreError, ImageError};

use self::quad::{Bounds, Lattice, Matrix, Point, Quad};
use super::{
    Graph,
    Graphics,
    batch::{BlendTexture, Vertex},
    blend_graph::BlendGraph,
    graph::{GraphResource, image_error},
    polygon::check_finite,
    state::{DrawSetting, DrawState},
    transform::IDENTITY_2D,
};
use crate::{Dx, Error, GraphicsError, Rect, RectF};

/// [`Dx::draw_rota_graph`]などでの、画像の置き方です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotaGraphStyle {
    /// 指定した座標に置く、画像の中の位置。回転と拡大の中心にもなります。`None`(既定値)なら、画像の中心です。
    ///
    /// 単位は画素で、画像の左上が(0.0, 0.0)です。反転しても、反転する前と同じ位置を指します。
    pub center: Option<(f32, f32)>,
    /// 横と縦の拡大率。既定値は(1.0, 1.0)です。
    pub rate: (f64, f64),
    /// 右回り(時計回り)に回転する角度(ラジアン)。既定値は0.0です。
    pub angle: f64,
    /// 画像の左右を反転するか。画像の範囲は変わりません。既定値は`false`です。
    pub reverse_x: bool,
    /// 画像の上下を反転するか。画像の範囲は変わりません。既定値は`false`です。
    pub reverse_y: bool,
}

impl Default for RotaGraphStyle {
    fn default() -> Self {
        Self {
            center: None,
            rate: (1.0, 1.0),
            angle: 0.0,
            reverse_x: false,
            reverse_y: false,
        }
    }
}

impl RotaGraphStyle {
    /// 画像の中心を基準に、縦横とも`rate`倍し、右回りに`angle`ラジアン回転する置き方を作ります。
    ///
    /// ```
    /// use dxrust::RotaGraphStyle;
    ///
    /// let style = RotaGraphStyle::new(2.0, 0.5);
    /// assert_eq!((style.rate, style.angle), ((2.0, 2.0), 0.5));
    /// ```
    pub fn new(rate: f64, angle: f64) -> Self {
        Self {
            rate: (rate, rate),
            angle,
            ..Default::default()
        }
    }

    /// 大きさが`size`の画像の中心を求め、値がすべて有限かを確かめて、四角形にする。
    fn quad(
        &self,
        name: &'static str,
        position: (f64, f64),
        size: (f64, f64),
    ) -> Result<Quad, CoreError> {
        let Self {
            center,
            rate,
            angle,
            reverse_x,
            reverse_y,
        } = *self;
        let center = center.map_or((size.0 / 2.0, size.1 / 2.0), |(x, y)| (x.into(), y.into()));
        check_finite(name, [position.0, position.1, center.0, center.1])?;
        check_finite(name, [rate.0, rate.1, angle])?;
        let position = [position.0, position.1];
        Ok(Quad::rotated(position, size, center, rate, angle).reversed((reverse_x, reverse_y)))
    }
}

/// [`Dx::draw_circle_gauge`]での、画像の置き方です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CircleGaugeStyle {
    /// 描き始める位置。真上が0.0で、右回りに1周すると100.0です。既定値は0.0です。
    pub start_percent: f64,
    /// 拡大率。既定値は1.0です。
    pub scale: f64,
    /// 画像と回る向きの、左右を反転するか。既定値は`false`です。
    pub reverse_x: bool,
    /// 画像と回る向きの、上下を反転するか。既定値は`false`です。
    pub reverse_y: bool,
}

impl Default for CircleGaugeStyle {
    fn default() -> Self {
        Self {
            start_percent: 0.0,
            scale: 1.0,
            reverse_x: false,
            reverse_y: false,
        }
    }
}

/// [`Dx::draw_chip_map`]で描く、チップ(小さい画像)の並びです。
///
/// ```
/// use dxrust::ChipMap;
///
/// // -1に何も描かない、整数の並びから作る。
/// let numbers = [0, 1, -1, 2];
/// let data: Vec<_> = numbers.iter().map(|&number| u32::try_from(number).ok()).collect();
/// let map = ChipMap { data: &data, width: 2 };
/// assert_eq!(map.data, [Some(0), Some(1), None, Some(2)]);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChipMap<'a> {
    /// 左上から右へ、1行ずつ並べたチップの番号。`None`には何も描きません。
    pub data: &'a [Option<u32>],
    /// 1行のチップの数。
    pub width: usize,
}

impl ChipMap<'_> {
    /// 行の数を返す。
    fn height(&self) -> Result<usize, CoreError> {
        if self.data.is_empty() {
            return Ok(0);
        }
        if self.width == 0 || !self.data.len().is_multiple_of(self.width) {
            let reason = "`data`の長さを、`width`の倍数にしてください";
            return Err(CoreError::invalid_argument("map", reason));
        }
        Ok(self.data.len() / self.width)
    }

    /// マップの全体。
    fn area(&self) -> Result<Rect, CoreError> {
        let limit = |size: usize| i32::try_from(size).unwrap_or(i32::MAX);
        Ok(Rect::new(0, 0, limit(self.width), limit(self.height()?)))
    }
}

/// タイルの頂点を、これだけ集めるたびに描く。
const TILE_VERTEX_NUM: usize = 6 * 1024;

/// 画像を描くために集めたもの。
struct Sprite<'a> {
    graphics: Rc<Graphics>,
    graph: &'a GraphResource,
    state: DrawState,
    diffuse: ColorU8,
    blend_graph: Option<BlendGraph>,
    /// 平行四辺形でない四角形を、細かく分けて描くか。
    divides: bool,
}

impl Sprite<'_> {
    fn size(&self) -> (f64, f64) {
        (self.graph.area.width.into(), self.graph.area.height.into())
    }

    /// `origin`は、描く範囲の左上の、画像の中の座標。
    fn blend_texture(&self, origin: [f64; 2]) -> Result<Option<BlendTexture>, GraphicsError> {
        self.blend_graph
            .as_ref()
            .map(|blend| blend.texture(blend.graph.resource(), self.graph, origin))
            .transpose()
    }

    /// 画像の`bounds`の範囲だけを使う頂点。`name`は、位置を決める引数の名前。
    fn vertex(
        &self,
        name: &'static str,
        point: Point,
        [left, top, right, bottom]: Bounds,
    ) -> Result<Vertex, CoreError> {
        let position = point.position.map(|value| value as f32);
        if !position.iter().all(|value| value.is_finite()) {
            let reason = "描く位置が`f32`で表せる範囲を超えないようにしてください";
            return Err(CoreError::invalid_argument(name, reason));
        }
        let GraphResource { texture, area, .. } = self.graph;
        let [x, y] = point.image;
        let uv = [
            (f64::from(area.x) + x.min(right).max(left)) / f64::from(texture.width),
            (f64::from(area.y) + y.min(bottom).max(top)) / f64::from(texture.height),
        ];
        Ok(Vertex::new(
            position,
            uv.map(|value| value as f32),
            self.diffuse,
        ))
    }

    fn draw_vertices(
        &self,
        blend: Option<&BlendTexture>,
        vertices: &[Vertex],
    ) -> Result<(), Error> {
        if self.blend_graph.as_ref().is_some_and(BlendGraph::hides_all) {
            return Ok(());
        }
        let view = &self.graph.texture.gpu()?.view;
        Ok(self
            .graphics
            .draw_blended_vertices(&self.state, view, blend, vertices)?)
    }

    /// `quad`の画像の範囲のうち、画像の内側にある部分を描く。
    fn draw_quad(&self, name: &'static str, quad: &Quad) -> Result<(), Error> {
        let origin = [quad.image[0], quad.image[1]];
        let (width, height) = self.size();
        // 描かれないときも、位置の誤りを知らせる。
        for position in quad.corners {
            let image = origin;
            self.vertex(name, Point { position, image }, quad.image)?;
        }
        let Some(quad) = quad.clip_image([0.0, 0.0, width, height]) else {
            return Ok(());
        };
        let blend = self.blend_texture(origin)?;
        let vertices = |cell: &Quad| -> Result<[Vertex; 6], CoreError> {
            let bounds = self.sampling_bounds(cell, quad.image, false);
            let mut vertices = [Vertex::new([0.0; 2], [0.0; 2], self.diffuse); 6];
            for (vertex, point) in vertices.iter_mut().zip(cell.triangles()) {
                *vertex = self.vertex(name, point, bounds)?;
            }
            Ok(vertices)
        };
        let divisions = if self.divides {
            quad.divisions(&self.matrix())
        } else {
            1
        };
        if divisions == 1 {
            return self.draw_vertices(blend.as_ref(), &vertices(&quad)?);
        }
        let mut all = Vec::with_capacity(6 * divisions * divisions);
        for y in 0..divisions {
            for x in 0..divisions {
                all.extend(vertices(&quad.cell(x, y, divisions))?);
            }
        }
        self.draw_vertices(blend.as_ref(), &all)
    }

    fn matrix(&self) -> Matrix {
        self.state.transform_2d.map(|row| row.map(f64::from))
    }

    /// `quad`に貼る画像の、読んでよい範囲。`image`は、`quad`を含む画像の範囲。
    /// `repeated`は、`quad`を繰り返し並べるか。
    fn sampling_bounds(&self, quad: &Quad, image: Bounds, repeated: bool) -> Bounds {
        quad::inset(image, quad.transformed(&self.matrix()).margin(repeated))
    }

    /// `quad`を、大きさが`(width, height)`の画面の`area`の内側に、繰り返し並べる。
    ///
    /// `quad`は、画像を1つ置く位置。`area`の左右と上下は、逆であってはならない。
    fn draw_tiles(&self, name: &'static str, quad: &Quad, area: Rect) -> Result<(), Error> {
        let area = if self.state.transform_2d == IDENTITY_2D {
            // 画面の外のタイルを並べない。
            let (width, height) = self.graphics.target.borrow().screen.size();
            match area.intersect(Rect::new(0, 0, width as i32, height as i32)) {
                Some(area) => area,
                None => return Ok(()),
            }
        } else if area.is_empty() {
            return Ok(());
        } else {
            area
        };
        let area = [area.left, area.top, area.right, area.bottom].map(f64::from);
        let lattice = Lattice::new(quad);
        let Some((columns, rows)) = lattice.covering(area) else {
            let reason = "拡大率を、並べるタイルの数が多すぎず、計算できる値にしてください";
            return Err(CoreError::invalid_argument(name, reason).into());
        };
        let blend = self.blend_texture([0.0; 2])?;
        let bounds = self.sampling_bounds(quad, quad.image, true);
        let mut vertices = Vec::with_capacity(TILE_VERTEX_NUM);
        for row in rows {
            for column in columns.clone() {
                let corners = lattice.corners(column as f64, row as f64, quad.image);
                for point in quad::fan(&quad::clip(corners, area)) {
                    vertices.push(self.vertex(name, point, bounds)?);
                }
                // 1つのタイルの三角形は6個以下で、頂点は18個以下になる。
                if vertices.len() + 18 > TILE_VERTEX_NUM {
                    self.draw_vertices(blend.as_ref(), &vertices)?;
                    vertices.clear();
                }
            }
        }
        self.draw_vertices(blend.as_ref(), &vertices)
    }
}

/// 描く元の範囲を、左、上、右、下の座標にする。
fn source_bounds(source: Rect) -> Result<Bounds, Error> {
    if source.is_empty() {
        return Err(image_error(ImageError::InvalidRect(source)));
    }
    let Rect {
        left,
        top,
        right,
        bottom,
    } = source;
    Ok([left, top, right, bottom].map(f64::from))
}

fn source_bounds_f(source: RectF) -> Result<Bounds, Error> {
    let RectF {
        left,
        top,
        right,
        bottom,
    } = source;
    check_finite("source", [left, top, right, bottom])?;
    if !(left < right && top < bottom) {
        let reason = "幅と高さを0より大きくしてください";
        return Err(CoreError::invalid_argument("source", reason).into());
    }
    Ok([left, top, right, bottom].map(f64::from))
}

/// `source`の大きさ。
fn bounds_size([left, top, right, bottom]: Bounds) -> (f64, f64) {
    (right - left, bottom - top)
}

fn to_f64((x, y): (f32, f32)) -> (f64, f64) {
    (x.into(), y.into())
}

/// 左上が`(x, y)`の、拡大しない四角形。
fn placed((x, y): (f64, f64), size: (f64, f64)) -> Result<Quad, CoreError> {
    check_finite("x, y", [x, y])?;
    Ok(Quad::upright([x, y], [x + size.0, y + size.1], size))
}

fn extended(
    name: &'static str,
    corner1: (f32, f32),
    corner2: (f32, f32),
    size: (f64, f64),
) -> Result<Quad, CoreError> {
    let (corner1, corner2) = (to_f64(corner1), to_f64(corner2));
    check_finite(name, [corner1.0, corner1.1, corner2.0, corner2.1])?;
    Ok(Quad::upright(corner1.into(), corner2.into(), size))
}

fn extended_rect(rect: Rect, size: (f64, f64)) -> Quad {
    let [left, top, right, bottom] = [rect.left, rect.top, rect.right, rect.bottom].map(f64::from);
    Quad::upright([left, top], [right, bottom], size)
}

fn modified(corners: [(f64, f64); 4], (width, height): (f64, f64)) -> Result<Quad, CoreError> {
    check_finite("corners", corners.into_iter().flat_map(|(x, y)| [x, y]))?;
    Ok(Quad {
        corners: corners.map(Into::into),
        image: [0.0, 0.0, width, height],
    })
}

fn corners_from_i32(corners: [(i32, i32); 4]) -> [(f64, f64); 4] {
    corners.map(|(x, y)| (x.into(), y.into()))
}

impl Graphics {
    /// 文字の代わりの画像を描く。設定されたブレンド画像は使わない。
    ///
    /// `quads`は、画像を分けた四角形。角ごとに、描画先の座標と、画像の座標を、左上、右上、左下、右下の順に並べる。
    /// 分けた四角形の中では、画像を一次式で貼る。`integer`の意味は、`DrawSetting::graph_state`と同じ。
    pub(crate) fn draw_font_image(
        self: &Rc<Self>,
        graph: &Graph,
        setting: &DrawSetting,
        integer: bool,
        color: ColorU8,
        quads: impl IntoIterator<Item = [([f64; 2], [f64; 2]); 4]>,
    ) -> Result<(), Error> {
        let graph = graph.resource();
        graph.texture.check_drawable(self)?;
        let sprite = Sprite {
            graphics: Rc::clone(self),
            state: setting.graph_state(graph.texture.transparency, integer),
            diffuse: setting.vertex_color(color),
            graph,
            blend_graph: None,
            divides: false,
        };
        let (width, height) = sprite.size();
        for corners in quads {
            let points = corners.map(|(position, image)| Point { position, image });
            // `f32`で表せないほど遠い位置では、字形と同じく、何も映らない。
            let mut positions = points.iter().flat_map(|point| point.position);
            if !positions.all(|value| (value as f32).is_finite()) {
                continue;
            }
            let bounds = sprite.sampling_bounds(
                &Quad::from_points(&points),
                [0.0, 0.0, width, height],
                false,
            );
            let [left_top, right_top, left_bottom, right_bottom] = points;
            let mut vertices = [Vertex::new([0.0; 2], [0.0; 2], sprite.diffuse); 6];
            for (vertex, point) in vertices.iter_mut().zip([
                left_top,
                right_top,
                left_bottom,
                right_bottom,
                left_bottom,
                right_top,
            ]) {
                *vertex = sprite.vertex("x, y", point, bounds)?;
            }
            sprite.draw_vertices(None, &vertices)?;
        }
        Ok(())
    }
}

impl Dx {
    /// `integer`は、座標が整数で、変形もしないか。`blend_graph`が`None`なら、設定されたものを使う。
    fn sprite<'a>(
        &self,
        graph: &'a Graph,
        trans: bool,
        integer: bool,
        blend_graph: Option<&BlendGraph>,
    ) -> Result<Sprite<'a>, Error> {
        let inner = self.enter();
        let graph = graph.get(inner)?;
        if let Some(blend_graph) = blend_graph {
            blend_graph.graph.get(inner)?;
        }
        let graphics = inner.graphics.get()?;
        graph.texture.check_drawable(&graphics)?;
        let blend_graph = blend_graph
            .cloned()
            .or_else(|| graphics.blend_graph.borrow().clone());
        let transparency = graph.texture.transparency.filter(|_| trans);
        let mut setting = inner.graphics.draw_setting.get();
        if let Some(blend_graph) = &blend_graph {
            let texture = &blend_graph.graph.resource().texture;
            texture.check_drawable(&graphics)?;
            setting = blend_graph.draw_setting(setting, transparency.is_some());
        }
        Ok(Sprite {
            state: setting.graph_state(transparency, integer),
            diffuse: setting.diffuse_color(),
            graphics,
            graph,
            blend_graph,
            divides: !setting.use_old_draw_modi_graph_code,
        })
    }

    /// 変形せずに、左上を`position`に置いて描く。引数は`Dx::sprite`と同じ。
    pub(super) fn draw_graph_at(
        &self,
        position: (f64, f64),
        graph: &Graph,
        trans: bool,
        integer: bool,
        blend_graph: Option<&BlendGraph>,
    ) -> Result<(), Error> {
        let sprite = self.sprite(graph, trans, integer, blend_graph)?;
        sprite.draw_quad("x, y", &placed(position, sprite.size())?)
    }

    /// `quad`は、画像の大きさから四角形を作る関数。
    fn draw_whole(
        &self,
        name: &'static str,
        graph: &Graph,
        trans: bool,
        quad: impl FnOnce((f64, f64)) -> Result<Quad, CoreError>,
    ) -> Result<(), Error> {
        let sprite = self.sprite(graph, trans, false, None)?;
        sprite.draw_quad(name, &quad(sprite.size())?)
    }

    /// 画像の`source`の範囲を描く。`source`は、範囲を調べた結果。`quad`は、範囲の大きさから四角形を作る関数。
    fn draw_source(
        &self,
        name: &'static str,
        (graph, source): (&Graph, Result<Bounds, Error>),
        trans: bool,
        integer: bool,
        quad: impl FnOnce((f64, f64)) -> Result<Quad, CoreError>,
    ) -> Result<(), Error> {
        self.enter();
        let source = source?;
        let sprite = self.sprite(graph, trans, integer, None)?;
        let quad = Quad {
            image: source,
            ..quad(bounds_size(source))?
        };
        sprite.draw_quad(name, &quad)
    }
}

/// 画像を変形して描く関数です。
///
/// 色と透過の扱いは、[`Dx::draw_graph`]と同じです。[`Dx::set_draw_mode`]で、拡大、縮小、回転したときの
/// 画素の選び方を変えられます。
///
/// 名前の末尾に`_f`が付く関数は、座標を小数で指定します。ほかの関数は、整数の座標を画素の境に合わせるため、
/// 拡大も回転もしない画像の画素が、画面の画素と正確に重なります。
///
/// 名前に`rect`が付く関数は、画像の`source`の範囲だけを、1つの画像とみなして描きます。`source`の座標は、
/// 画像の左上が(0, 0)です。画像からはみ出した部分には何も描かず、残りの部分の位置と大きさは変わりません。
///
/// 大きさが0になるときは、何も描かずに成功します。
///
/// # Errors
///
/// - 座標、拡大率、角度などが無限大か非数のとき、描く位置が`f32`で表せる範囲を超えるとき:
///   [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
/// - 整数の`source`が空か、左右か上下が逆のとき: [`ImageError::InvalidRect`](crate::ImageError::InvalidRect)
/// - 小数の`source`の幅か高さが0以下のとき: [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
/// - [`Dx::set_blend_graph`]で設定した画像が、現在の描画先のとき:
///   [`GraphicsError::DrawScreenInUse`](crate::GraphicsError::DrawScreenInUse)
/// - ほかは、[`Dx::draw_graph`]と同じです。
impl Dx {
    /// 画像ファイルを読み込み、左上が`(x, y)`になるように描きます。`LoadGraphScreen`に当たります。
    ///
    /// 描いた画像は、すぐに解放します。繰り返し描くなら、[`Dx::load_graph`]で読み込んだ画像を使ってください。
    ///
    /// # Errors
    ///
    /// 読み込めないときは、[`Dx::load_graph`]と同じ`Error`を返します。
    pub fn load_graph_screen(
        &self,
        x: i32,
        y: i32,
        path: impl AsRef<Path>,
        trans: bool,
    ) -> Result<(), Error> {
        let graph = self.load_graph(path)?;
        self.draw_graph(x, y, &graph, trans)
    }

    /// 画像の左右と上下を反転して描きます。`DrawReverseGraph`と`DrawTurnGraph`に当たります。
    ///
    /// `(x, y)`は、反転した後の画像の左上です。`reverse`は、左右を反転するかと、上下を反転するかです。
    /// `DrawTurnGraph`は、`(true, false)`と同じです。
    #[doc(alias = "DrawTurnGraph")]
    pub fn draw_reverse_graph(
        &self,
        x: i32,
        y: i32,
        reverse: (bool, bool),
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        self.draw_whole("x, y", graph, trans, |size| {
            Ok(placed((x.into(), y.into()), size)?.reversed(reverse))
        })
    }

    /// 画像の左右と上下を反転して、小数の座標に描きます。`DrawReverseGraphF`と`DrawTurnGraphF`に当たります。
    ///
    /// [`Dx::draw_reverse_graph`]を参照してください。
    #[doc(alias = "DrawTurnGraphF")]
    pub fn draw_reverse_graph_f(
        &self,
        x: f32,
        y: f32,
        reverse: (bool, bool),
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        self.draw_whole("x, y", graph, trans, |size| {
            Ok(placed((x.into(), y.into()), size)?.reversed(reverse))
        })
    }

    /// 画像を、`rect`に合わせて拡大か縮小して描きます。`DrawExtendGraph`に当たります。
    ///
    /// [`Rect`]の右と下の辺は、描く範囲に含みません。左右が逆なら左右を、上下が逆なら上下を反転して描きます。
    pub fn draw_extend_graph(&self, rect: Rect, graph: &Graph, trans: bool) -> Result<(), Error> {
        self.draw_whole("rect", graph, trans, |size| Ok(extended_rect(rect, size)))
    }

    /// 画像を、小数の座標に合わせて拡大か縮小して描きます。`DrawExtendGraphF`に当たります。
    ///
    /// `corner1`に画像の左上を、`corner2`に画像の右下を置きます。左右が逆なら左右を、上下が逆なら上下を
    /// 反転して描きます。
    pub fn draw_extend_graph_f(
        &self,
        corner1: (f32, f32),
        corner2: (f32, f32),
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        const NAME: &str = "corner1, corner2";
        self.draw_whole(NAME, graph, trans, |size| {
            extended(NAME, corner1, corner2, size)
        })
    }

    /// 画像を拡大、回転、反転して描きます。
    /// `DrawRotaGraph`、`DrawRotaGraph2`、`DrawRotaGraph3`と、それぞれの`Fast`が付く関数に当たります。
    ///
    /// 画像の[`RotaGraphStyle::center`]の位置を、画素`(x, y)`の左上の角に置きます。ただし、描く四角形が傾いておらず、
    /// 左右か上下の辺が両方とも画素の中心を通るときは、画素の境に合うように、右か下に半画素ずらします。
    /// 幅や高さが奇数の画像を拡大せずに描くと、画像の中央の画素が、画素`(x, y)`に重なります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, graph: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use std::f64::consts::PI;
    ///
    /// use dxrust::RotaGraphStyle;
    ///
    /// // 画像の中心を(320, 240)に置き、2倍に拡大して、右回りに45度回転する。
    /// dx.draw_rota_graph(320, 240, &RotaGraphStyle::new(2.0, PI / 4.0), graph, true)?;
    ///
    /// // 画像の左上を(100, 100)に置き、横だけを拡大する。
    /// let style = RotaGraphStyle {
    ///     center: Some((0.0, 0.0)),
    ///     rate: (3.0, 1.0),
    ///     ..Default::default()
    /// };
    /// dx.draw_rota_graph(100, 100, &style, graph, true)?;
    /// # Ok(())
    /// # }
    /// ```
    #[doc(alias = "DrawRotaGraph2")]
    #[doc(alias = "DrawRotaGraph3")]
    #[doc(alias = "DrawRotaGraphFast")]
    #[doc(alias = "DrawRotaGraphFast2")]
    #[doc(alias = "DrawRotaGraphFast3")]
    pub fn draw_rota_graph(
        &self,
        x: i32,
        y: i32,
        style: &RotaGraphStyle,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        const NAME: &str = "x, y, style";
        self.draw_whole(NAME, graph, trans, |size| {
            Ok(style.quad(NAME, (x.into(), y.into()), size)?.aligned())
        })
    }

    /// 画像を、小数の座標を中心に、拡大、回転、反転して描きます。
    /// `DrawRotaGraphF`、`DrawRotaGraph2F`、`DrawRotaGraph3F`と、それぞれの`Fast`が付く関数に当たります。
    ///
    /// 画像の[`RotaGraphStyle::center`]の位置を、必ず`(x, y)`に置きます。[`Dx::draw_rota_graph`]と違い、
    /// 半画素のずれを直しません。
    #[doc(alias = "DrawRotaGraph2F")]
    #[doc(alias = "DrawRotaGraph3F")]
    #[doc(alias = "DrawRotaGraphFastF")]
    #[doc(alias = "DrawRotaGraphFast2F")]
    #[doc(alias = "DrawRotaGraphFast3F")]
    pub fn draw_rota_graph_f(
        &self,
        x: f32,
        y: f32,
        style: &RotaGraphStyle,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        const NAME: &str = "x, y, style";
        self.draw_whole(NAME, graph, trans, |size| {
            style.quad(NAME, (x.into(), y.into()), size)
        })
    }

    /// 画像を、自由な形の四角形に合わせて描きます。`DrawModiGraph`に当たります。
    ///
    /// `corners`は、画像の左上、右上、右下、左下を置く座標です。画像の中の点は、四角形の向かい合う辺を同じ割合で
    /// 分ける点を結んで決めます。遠近は付きません。
    pub fn draw_modi_graph(
        &self,
        corners: [(i32, i32); 4],
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        self.draw_whole("corners", graph, trans, |size| {
            modified(corners_from_i32(corners), size)
        })
    }

    /// 画像を、小数の座標で指定した、自由な形の四角形に合わせて描きます。`DrawModiGraphF`に当たります。
    ///
    /// [`Dx::draw_modi_graph`]を参照してください。
    pub fn draw_modi_graph_f(
        &self,
        corners: [(f32, f32); 4],
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        self.draw_whole("corners", graph, trans, |size| {
            modified(corners.map(to_f64), size)
        })
    }

    /// 平行四辺形でない四角形に画像を貼るとき、2つの三角形だけで描くかを設定します。
    /// `SetUseOldDrawModiGraphCodeFlag`に当たります。
    ///
    /// `true`にすると、[`Dx::draw_modi_graph`]などが速くなりますが、2つの三角形の境で画像が折れ曲がります。
    /// 既定値は`false`です。
    pub fn set_use_old_draw_modi_graph_code_flag(&self, use_old: bool) {
        self.update_draw_setting(|setting| setting.use_old_draw_modi_graph_code = use_old);
    }

    /// 画像の一部を、左上が`(x, y)`になるように描きます。`DrawRectGraph`に当たります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, sheet: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::Rect;
    ///
    /// // 画像の(64, 0)から、幅32、高さ48の範囲を描く。
    /// dx.draw_rect_graph(10, 20, Rect::new(64, 0, 64 + 32, 48), sheet, true)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn draw_rect_graph(
        &self,
        x: i32,
        y: i32,
        source: Rect,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        let source = source_bounds(source);
        self.draw_source("x, y", (graph, source), trans, true, |size| {
            placed((x.into(), y.into()), size)
        })
    }

    /// 画像の一部を、左上が小数の座標`(x, y)`になるように描きます。
    /// `DrawRectGraphF`と`DrawRectGraphF2`に当たります。
    ///
    /// `source`には、[`Rect`]と[`RectF`]のどちらも渡せます。
    #[doc(alias = "DrawRectGraphF2")]
    pub fn draw_rect_graph_f(
        &self,
        x: f32,
        y: f32,
        source: impl Into<RectF>,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        let source = source_bounds_f(source.into());
        self.draw_source("x, y", (graph, source), trans, false, |size| {
            placed((x.into(), y.into()), size)
        })
    }

    /// 画像の一部を、左右と上下を反転して描きます。`ReverseXFlag`か`ReverseYFlag`を付けた`DrawRectGraph`に当たります。
    ///
    /// 引数の意味は、[`Dx::draw_rect_graph`]と[`Dx::draw_reverse_graph`]と同じです。
    #[doc(alias = "DrawRectGraph")]
    pub fn draw_rect_reverse_graph(
        &self,
        x: i32,
        y: i32,
        source: Rect,
        reverse: (bool, bool),
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        let source = source_bounds(source);
        self.draw_source("x, y", (graph, source), trans, false, |size| {
            Ok(placed((x.into(), y.into()), size)?.reversed(reverse))
        })
    }

    /// 画像の一部を、左右と上下を反転して、小数の座標に描きます。
    /// `ReverseXFlag`か`ReverseYFlag`を付けた`DrawRectGraphF`と`DrawRectGraphF2`に当たります。
    ///
    /// [`Dx::draw_rect_reverse_graph`]を参照してください。
    #[doc(alias = "DrawRectGraphF")]
    #[doc(alias = "DrawRectGraphF2")]
    pub fn draw_rect_reverse_graph_f(
        &self,
        x: f32,
        y: f32,
        source: impl Into<RectF>,
        reverse: (bool, bool),
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        let source = source_bounds_f(source.into());
        self.draw_source("x, y", (graph, source), trans, false, |size| {
            Ok(placed((x.into(), y.into()), size)?.reversed(reverse))
        })
    }

    /// 画像の一部を、`rect`に合わせて拡大か縮小して描きます。`DrawRectExtendGraph`に当たります。
    ///
    /// `rect`の意味は、[`Dx::draw_extend_graph`]と同じです。
    pub fn draw_rect_extend_graph(
        &self,
        rect: Rect,
        source: Rect,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        let source = source_bounds(source);
        self.draw_source("rect", (graph, source), trans, false, |size| {
            Ok(extended_rect(rect, size))
        })
    }

    /// 画像の一部を、小数の座標に合わせて拡大か縮小して描きます。
    /// `DrawRectExtendGraphF`と`DrawRectExtendGraphF2`に当たります。
    ///
    /// `corner1`と`corner2`の意味は、[`Dx::draw_extend_graph_f`]と同じです。
    #[doc(alias = "DrawRectExtendGraphF2")]
    pub fn draw_rect_extend_graph_f(
        &self,
        corner1: (f32, f32),
        corner2: (f32, f32),
        source: impl Into<RectF>,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        const NAME: &str = "corner1, corner2";
        let source = source_bounds_f(source.into());
        self.draw_source(NAME, (graph, source), trans, false, |size| {
            extended(NAME, corner1, corner2, size)
        })
    }

    /// 画像の一部を、拡大、回転、反転して描きます。
    /// `DrawRectRotaGraph`、`DrawRectRotaGraph2`、`DrawRectRotaGraph3`と、それぞれの`Fast`が付く関数に当たります。
    ///
    /// `style`の意味は、[`Dx::draw_rota_graph`]と同じです。[`RotaGraphStyle::center`]は、`source`の左上から数えます。
    #[doc(alias = "DrawRectRotaGraph2")]
    #[doc(alias = "DrawRectRotaGraph3")]
    #[doc(alias = "DrawRectRotaGraphFast")]
    #[doc(alias = "DrawRectRotaGraphFast2")]
    #[doc(alias = "DrawRectRotaGraphFast3")]
    pub fn draw_rect_rota_graph(
        &self,
        x: i32,
        y: i32,
        source: Rect,
        style: &RotaGraphStyle,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        const NAME: &str = "x, y, style";
        let source = source_bounds(source);
        self.draw_source(NAME, (graph, source), trans, false, |size| {
            Ok(style.quad(NAME, (x.into(), y.into()), size)?.aligned())
        })
    }

    /// 画像の一部を、小数の座標を中心に、拡大、回転、反転して描きます。
    /// `DrawRectRotaGraphF`、`DrawRectRotaGraph2F`、`DrawRectRotaGraph3F`と、それぞれの`Fast`が付く関数に当たります。
    ///
    /// `style`の意味は、[`Dx::draw_rota_graph_f`]と同じです。[`RotaGraphStyle::center`]は、`source`の左上から数えます。
    #[doc(alias = "DrawRectRotaGraph2F")]
    #[doc(alias = "DrawRectRotaGraph3F")]
    #[doc(alias = "DrawRectRotaGraphFastF")]
    #[doc(alias = "DrawRectRotaGraphFast2F")]
    #[doc(alias = "DrawRectRotaGraphFast3F")]
    pub fn draw_rect_rota_graph_f(
        &self,
        x: f32,
        y: f32,
        source: impl Into<RectF>,
        style: &RotaGraphStyle,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        const NAME: &str = "x, y, style";
        let source = source_bounds_f(source.into());
        self.draw_source(NAME, (graph, source), trans, false, |size| {
            style.quad(NAME, (x.into(), y.into()), size)
        })
    }

    /// 画像の一部を、自由な形の四角形に合わせて描きます。`DrawRectModiGraph`に当たります。
    ///
    /// `corners`は、`source`の左上、右上、右下、左下を置く座標です。[`Dx::draw_modi_graph`]を参照してください。
    pub fn draw_rect_modi_graph(
        &self,
        corners: [(i32, i32); 4],
        source: Rect,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        let source = source_bounds(source);
        self.draw_source("corners", (graph, source), trans, false, |size| {
            modified(corners_from_i32(corners), size)
        })
    }

    /// 画像の一部を、小数の座標で指定した、自由な形の四角形に合わせて描きます。`DrawRectModiGraphF`に当たります。
    ///
    /// [`Dx::draw_rect_modi_graph`]を参照してください。
    pub fn draw_rect_modi_graph_f(
        &self,
        corners: [(f32, f32); 4],
        source: impl Into<RectF>,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        let source = source_bounds_f(source.into());
        self.draw_source("corners", (graph, source), trans, false, |size| {
            modified(corners.map(to_f64), size)
        })
    }

    /// チップを並べて、マップを描きます。`DrawChipMap`に当たります。
    ///
    /// `(x, y)`は、マップの左上を置く座標です。`chips`は、チップの番号の順に並べた画像です。
    /// チップの間隔は、`chips`の最初の画像の大きさになります。大きさの違うチップは、左上をそろえて、元の大きさで描きます。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, chips: &[dxrust::Graph]) -> Result<(), dxrust::Error> {
    /// use dxrust::ChipMap;
    ///
    /// let map = ChipMap {
    ///     data: &[
    ///         Some(0), Some(0), Some(1), //
    ///         Some(2), None, Some(1),
    ///     ],
    ///     width: 3,
    /// };
    /// dx.draw_chip_map(0, 0, &map, chips, true)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`ChipMap::data`]の長さが、[`ChipMap::width`]の倍数でないとき:
    ///   [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
    /// - 描く範囲に、`chips`にない番号があるとき: [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)。
    ///   このときは、何も描きません。
    /// - ほかは、[`Dx::draw_graph`]と同じです。
    pub fn draw_chip_map(
        &self,
        x: i32,
        y: i32,
        map: &ChipMap<'_>,
        chips: &[Graph],
        trans: bool,
    ) -> Result<(), Error> {
        self.enter();
        self.draw_chip_map_rect(x, y, map, map.area()?, chips, trans)
    }

    /// チップを並べて、マップの一部を描きます。引数の多い`DrawChipMap`に当たります。
    ///
    /// `area`は、描くチップの範囲で、単位はチップの数です。`(x, y)`は、`area`の左上を置く座標です。
    /// マップからはみ出した部分には何も描かず、残りの部分の位置は変わりません。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, map: &dxrust::ChipMap, chips: &[dxrust::Graph]) -> Result<(), dxrust::Error> {
    /// use dxrust::Rect;
    ///
    /// // 32×32のチップのマップを、640×480の画面に合わせてスクロールして表示する。
    /// let (scroll_x, scroll_y) = (100, 50);
    /// let (column, row) = (scroll_x / 32, scroll_y / 32);
    /// let area = Rect::new(column, row, column + 21, row + 16);
    /// dx.draw_chip_map_rect(-(scroll_x % 32), -(scroll_y % 32), map, area, chips, true)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Dx::draw_chip_map`]と同じです。
    #[doc(alias = "DrawChipMap")]
    pub fn draw_chip_map_rect(
        &self,
        x: i32,
        y: i32,
        map: &ChipMap<'_>,
        area: Rect,
        chips: &[Graph],
        trans: bool,
    ) -> Result<(), Error> {
        self.enter().graphics.get()?;
        let Some(visible) = area.intersect(map.area()?) else {
            return Ok(());
        };
        let mut cells = Vec::new();
        for row in visible.top..visible.bottom {
            // `visible`は、`data`の行と列の範囲の内側にある。
            let start = row as usize * map.width;
            let columns = start + visible.left as usize..start + visible.right as usize;
            for (column, number) in (visible.left..).zip(&map.data[columns]) {
                let Some(number) = number else {
                    continue;
                };
                let chip = usize::try_from(*number).ok().and_then(|i| chips.get(i));
                let chip = chip.ok_or(CoreError::invalid_argument(
                    "map",
                    "チップの番号を、`chips`の数より小さくしてください",
                ))?;
                let offset = |value: i32, start: i32| f64::from(value) - f64::from(start);
                cells.push((offset(column, area.left), offset(row, area.top), chip));
            }
        }
        let Some(first) = chips.first() else {
            return Ok(());
        };
        let (width, height) = self.graph_size(first)?;
        for (column, row, chip) in cells {
            let position = (
                f64::from(x) + column * f64::from(width),
                f64::from(y) + row * f64::from(height),
            );
            self.draw_graph_at(position, chip, trans, true, None)?;
        }
        Ok(())
    }

    /// 画像を敷き詰めて、`rect`の内側を埋めます。`DrawTile`に当たります。
    ///
    /// 画像を`rate`倍し、右回りに`angle`ラジアン回転して、すき間なく並べます。`rect`の左右か上下が逆なら、入れ替えます。
    ///
    /// 1つの画像の中心を、`rect`の中心に置きます。`offset`は、この位置から、画像を左と上にずらす画素の数です。
    /// ずらす量も、拡大と回転に合わせて変わります。値を少しずつ変えると、模様が流れて見えます。
    ///
    /// 並べる画像が8388608個を超えるときは、`Error`になります。[`Dx::set_transform_to_2d`]の行列がなければ、
    /// 画面の外に並べる分は数えません。
    ///
    /// # Errors
    ///
    /// - `rate`が0以下のときと、大きすぎるか、並べる画像が多すぎるとき: [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
    /// - ほかは、[`Dx::draw_graph`]と同じです。
    pub fn draw_tile(
        &self,
        rect: Rect,
        offset: (i32, i32),
        rate: f64,
        angle: f64,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        const NAME: &str = "rect, rate, angle";
        self.enter();
        check_finite(NAME, [rate, angle])?;
        if rate <= 0.0 {
            let reason = "拡大率は0より大きくしてください";
            return Err(CoreError::invalid_argument("rate", reason).into());
        }
        let sprite = self.sprite(graph, trans, false, None)?;
        let (width, height) = sprite.size();
        let rect = rect.adjust();
        // 大きさが奇数でも、画像の画素の境を画面の画素の境に合わせる。
        let middle = |start: i32, end: i32| (f64::from(start) + f64::from(end)) / 2.0;
        let position = [
            middle(rect.left, rect.right).floor(),
            middle(rect.top, rect.bottom).floor(),
        ];
        // 大きさの倍数だけずらしても、模様は変わらない。
        let center = |size: f64, offset: i32| (size / 2.0).floor() + f64::from(offset) % size;
        let center = (center(width, offset.0), center(height, offset.1));
        let quad = Quad::rotated(position, (width, height), center, (rate, rate), angle);
        sprite.draw_tiles(NAME, &quad, rect)
    }

    /// 画像を、円グラフのように、中心から見た角度の範囲だけ描きます。`DrawCircleGauge`に当たります。
    ///
    /// 画像の中心を`(x, y)`に置き、[`CircleGaugeStyle::start_percent`]から`percent`までの範囲を描きます。
    /// どちらも、真上が0.0で、右回りに1周すると100.0です。0.0より小さい値と、100.0より大きい値も使えます。
    /// `percent`が`start_percent`以下なら何も描かず、差が100.0以上なら画像の全体を描きます。
    ///
    /// 画像の透過は、いつも有効です。`(x, y)`と画素の位置の関係は、[`Dx::draw_rota_graph`]と同じです。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, gauge: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::CircleGaugeStyle;
    ///
    /// // 真上から右回りに、残り時間の30%の分だけ描く。
    /// dx.draw_circle_gauge(100, 100, 30.0, &CircleGaugeStyle::default(), gauge)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn draw_circle_gauge(
        &self,
        x: i32,
        y: i32,
        percent: f64,
        style: &CircleGaugeStyle,
        graph: &Graph,
    ) -> Result<(), Error> {
        self.draw_gauge((x.into(), y.into()), percent, style, graph, Quad::aligned)
    }

    /// 画像を、小数の座標を中心に、円グラフのように描きます。`DrawCircleGaugeF`に当たります。
    ///
    /// [`Dx::draw_circle_gauge`]を参照してください。半画素のずれは直しません。
    pub fn draw_circle_gauge_f(
        &self,
        x: f32,
        y: f32,
        percent: f64,
        style: &CircleGaugeStyle,
        graph: &Graph,
    ) -> Result<(), Error> {
        self.draw_gauge((x.into(), y.into()), percent, style, graph, |quad| quad)
    }

    /// `adjust`は、画像を置く四角形を調整する関数。
    fn draw_gauge(
        &self,
        position: (f64, f64),
        percent: f64,
        style: &CircleGaugeStyle,
        graph: &Graph,
        adjust: impl FnOnce(Quad) -> Quad,
    ) -> Result<(), Error> {
        const NAME: &str = "x, y, style";
        self.enter();
        let CircleGaugeStyle {
            start_percent,
            scale,
            reverse_x,
            reverse_y,
        } = *style;
        check_finite("percent", [percent])?;
        check_finite("style", [start_percent])?;
        let sprite = self.sprite(graph, true, false, None)?;
        let rota = RotaGraphStyle {
            reverse_x,
            reverse_y,
            ..RotaGraphStyle::new(scale, 0.0)
        };
        let quad = adjust(rota.quad(NAME, position, sprite.size())?);
        let turns = percent / 100.0 - start_percent / 100.0;
        if turns <= 0.0 {
            return Ok(());
        }
        if turns >= 1.0 {
            return sprite.draw_quad(NAME, &quad);
        }
        let start = start_percent / 100.0;
        let points: Vec<_> = quad::sector(sprite.size(), start, start + turns)
            .into_iter()
            .map(|image| quad.point_at(image))
            .collect();
        let bounds = sprite.sampling_bounds(&quad, quad.image, false);
        let vertices = quad::fan(&points)
            .map(|point| sprite.vertex(NAME, point, bounds))
            .collect::<Result<Vec<_>, _>>()?;
        let blend = sprite.blend_texture([0.0; 2])?;
        sprite.draw_vertices(blend.as_ref(), &vertices)
    }
}
