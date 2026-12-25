//! カメラの方を向く画像(ビルボード)の描画。

use dxrust_core::{
    Error as CoreError,
    math::{Real, Vector3, VectorD},
};

use super::{
    Graph,
    batch::Topology,
    polygon::{LocalVertex, Painter, check_finite, check_position},
};
use crate::{Dx, Error, Rect};

/// [`Dx::draw_billboard_3d`]での、画像の置き方です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BillboardStyle {
    /// 指定した座標に置く、画像の中の位置。回転の中心にもなります。
    ///
    /// 画像の左下が(0.0, 0.0)、右上が(1.0, 1.0)です。Y座標は、上へ向かって大きくなります。既定値は(0.5, 0.5)です。
    pub center: (f32, f32),
    /// 画像の幅の、3D空間での長さ。高さは、画像の縦横比から決まります。既定値は1.0です。
    pub size: f32,
    /// 左回り(反時計回り)に回転する角度(ラジアン)。既定値は0.0です。
    pub angle: f32,
    /// 画像の左右を反転するか。画像の範囲は変わりません。既定値は`false`です。
    pub reverse_x: bool,
    /// 画像の上下を反転するか。画像の範囲は変わりません。既定値は`false`です。
    pub reverse_y: bool,
}

impl Default for BillboardStyle {
    fn default() -> Self {
        Self {
            center: (0.5, 0.5),
            size: 1.0,
            angle: 0.0,
            reverse_x: false,
            reverse_y: false,
        }
    }
}

/// [`Dx::draw_rota_graph_3d`]での、画像の置き方です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotaGraph3dStyle {
    /// 指定した座標に置く、画像の中の位置。回転と拡大の中心にもなります。`None`(既定値)なら、画像の中心です。
    ///
    /// 単位は画素で、画像の左下が(0.0, 0.0)です。Y座標は、上へ向かって大きくなります。
    pub center: Option<(f32, f32)>,
    /// 横と縦の拡大率。既定値は(1.0, 1.0)です。
    pub rate: (f64, f64),
    /// 左回り(反時計回り)に回転する角度(ラジアン)。既定値は0.0です。
    pub angle: f64,
    /// 画像の左右を反転するか。画像の範囲は変わりません。既定値は`false`です。
    pub reverse_x: bool,
    /// 画像の上下を反転するか。画像の範囲は変わりません。既定値は`false`です。
    pub reverse_y: bool,
}

impl Default for RotaGraph3dStyle {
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

/// 回転する前の、画像の範囲。カメラの右と上の向きの、3D空間での長さで表す。
#[derive(Debug, Clone, Copy)]
pub(super) struct Board {
    /// 指定した座標から見た、画像の左下の位置。
    left_bottom: (f64, f64),
    size: (f64, f64),
    angle: f64,
    reverse: (bool, bool),
}

impl BillboardStyle {
    /// 大きさが`width`×`height`の画像の範囲を求める。
    pub(super) fn board(&self, (width, height): (f32, f32)) -> Result<Board, CoreError> {
        let Self {
            center: (center_x, center_y),
            size,
            angle,
            reverse_x,
            reverse_y,
        } = *self;
        check_finite("style", [center_x, center_y, size, angle])?;
        let size = f64::from(size);
        let size = (size, size * f64::from(height) / f64::from(width));
        Ok(Board {
            left_bottom: (-f64::from(center_x) * size.0, -f64::from(center_y) * size.1),
            size,
            angle: angle.into(),
            reverse: (reverse_x, reverse_y),
        })
    }
}

impl Board {
    /// 画像の左上、右上、左下、右下の位置。
    fn corners(&self) -> [(f64, f64); 4] {
        let (left, bottom) = self.left_bottom;
        let (right, top) = (left + self.size.0, bottom + self.size.1);
        let (sin, cos) = self.angle.sin_cos();
        [(left, top), (right, top), (left, bottom), (right, bottom)]
            .map(|(x, y)| (x * cos - y * sin, x * sin + y * cos))
    }
}

/// 画像を2つの三角形に分ける、`Painter::board_vertices`の頂点の番号。
pub(super) const BOARD_INDICES: [usize; 6] = [0, 1, 2, 3, 2, 1];

impl Painter<'_> {
    /// `name`は、位置と大きさを決める引数の名前。
    fn draw_board(
        &self,
        name: &'static str,
        position: VectorD,
        board: Board,
        trans: bool,
    ) -> Result<(), Error> {
        self.draw_corners(name, position, board.corners(), board.reverse, trans)
    }

    /// `position`に置く`board`の、左上、右上、左下、右下の、ワールド行列で変換する前の座標と、テクスチャの座標。
    pub(super) fn board_vertices(
        &self,
        position: VectorD,
        board: &Board,
    ) -> [(VectorD, [f32; 2]); 4] {
        self.corner_vertices(position, board.corners(), board.reverse)
    }

    /// 画像の左上、右上、左下、右下を、`position`からカメラの右と上の向きに`corners`だけ離れた位置に描く。
    fn draw_corners(
        &self,
        name: &'static str,
        position: VectorD,
        corners: [(f64, f64); 4],
        reverse: (bool, bool),
        trans: bool,
    ) -> Result<(), Error> {
        let diffuse = self.setting.diffuse_color();
        let vertices = self
            .corner_vertices(position, corners, reverse)
            .map(|(position, uv)| LocalVertex::without_light(position, uv, diffuse));
        let state = self.graph_state(Topology::Triangles, trans);
        self.draw_3d(name, state, vertices, &BOARD_INDICES)
    }

    /// `position`からカメラの右と上の向きに`corners`だけ離れた4つの座標と、テクスチャの座標。
    fn corner_vertices(
        &self,
        position: VectorD,
        corners: [(f64, f64); 4],
        (reverse_x, reverse_y): (bool, bool),
    ) -> [(VectorD, [f32; 2]); 4] {
        let [mut left, mut top, mut right, mut bottom] = self.area_uv();
        if reverse_x {
            std::mem::swap(&mut left, &mut right);
        }
        if reverse_y {
            std::mem::swap(&mut top, &mut bottom);
        }
        let uvs = [[left, top], [right, top], [left, bottom], [right, bottom]];
        let (right, up) = self.billboard_axes();
        std::array::from_fn(|i| {
            let (x, y) = corners[i];
            (position + right * x + up * y, uvs[i])
        })
    }
}

/// カメラの方を向く画像を描く関数です。
///
/// 画像は、いつも画面と平行になります。座標は、`f32`でも`f64`でも指定できます。原点から遠い座標では、
/// `f64`にすると、位置がずれません。
///
/// `trans`の意味は[`Dx::draw_graph`]と同じです。色は、[`Dx::set_draw_blend_mode`]と[`Dx::set_draw_bright`]などの
/// 設定で変わります。[`Dx::set_use_z_buffer_3d`]や[`Dx::set_fog_enable`]などの3D描画の設定にも従いますが、
/// [`Dx::set_use_back_culling`]の設定には従いません。
///
/// [`Dx::set_transform_to_world`]の行列は、カメラの方に向けた後の画像に掛けます。回転を含む行列では、
/// 画像がカメラの方を向かなくなります。
///
/// # Errors
///
/// - 座標、大きさ、角度などが無限大か非数のとき: [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)
/// - カメラから見た画像の位置が、`f32`で表せる範囲を超えるとき:
///   [`CoreError::InvalidArgument`](crate::CoreError::InvalidArgument)。
///   [`Dx::set_vertical_fog_enable`]が有効なら、ワールド座標のY座標が範囲を超えるときも同じです。
/// - ほかは、[`Dx::draw_graph`]と同じです。
impl Dx {
    /// 画像を、カメラの方を向く板として描きます。`DrawBillboard3D`に当たります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, tree: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::{BillboardStyle, Vector};
    ///
    /// // 画像の下端の中央を地面に置く。
    /// let style = BillboardStyle {
    ///     center: (0.5, 0.0),
    ///     size: 200.0,
    ///     ..Default::default()
    /// };
    /// dx.draw_billboard_3d(Vector::new(320.0, 0.0, 500.0), &style, tree, true)?;
    /// # Ok(())
    /// # }
    /// ```
    #[doc(alias = "DrawBillboard3D")]
    pub fn draw_billboard_3d<T: Real>(
        &self,
        position: Vector3<T>,
        style: &BillboardStyle,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        self.enter();
        let position = check_position("position", position)?;
        let board = style.board(self.graph_size_f(graph)?)?;
        self.polygon_painter(Some(graph))?
            .draw_board("position, style", position, board, trans)
    }

    /// 画像の`rect`の範囲だけを、カメラの方を向く板として描きます。`DrawRectBillboard3D`に当たります。
    ///
    /// `rect`の座標は、画像の左上が(0, 0)です。`style`の大きさと位置は、`rect`の範囲を1つの画像とみなして決めます。
    ///
    /// # Errors
    ///
    /// `rect`が空か、画像からはみ出すときは、[`ImageError::InvalidRect`](crate::ImageError::InvalidRect)を返します。
    /// ほかは、[`Dx::draw_billboard_3d`]と同じです。
    #[doc(alias = "DrawRectBillboard3D")]
    pub fn draw_rect_billboard_3d<T: Real>(
        &self,
        position: Vector3<T>,
        rect: Rect,
        style: &BillboardStyle,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        let graph = self.derivation_graph(graph, rect)?;
        self.draw_billboard_3d(position, style, &graph, trans)
    }

    /// 画像を、カメラの方を向く、自由な形の四角形として描きます。`DrawModiBillboard3D`に当たります。
    ///
    /// `corners`は、画像の左上、右上、右下、左下を置く位置です。`position`から、カメラの右の向きと上の向きに
    /// 離す長さで指定します。
    #[doc(alias = "DrawModiBillboard3D")]
    pub fn draw_modi_billboard_3d<T: Real>(
        &self,
        position: Vector3<T>,
        corners: [(f32, f32); 4],
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        self.enter();
        let position = check_position("position", position)?;
        check_finite("corners", corners.into_iter().flat_map(|(x, y)| [x, y]))?;
        let [left_top, right_top, right_bottom, left_bottom] =
            corners.map(|(x, y)| (f64::from(x), f64::from(y)));
        self.polygon_painter(Some(graph))?.draw_corners(
            "position, corners",
            position,
            [left_top, right_top, left_bottom, right_bottom],
            (false, false),
            trans,
        )
    }

    /// 画像を、中心が`position`になるように描きます。`DrawGraph3D`に当たります。
    ///
    /// 画像の1画素が、3D空間の長さの1になります。
    #[doc(alias = "DrawGraph3D")]
    pub fn draw_graph_3d<T: Real>(
        &self,
        position: Vector3<T>,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        self.draw_rota(
            "position",
            position,
            &RotaGraph3dStyle::default(),
            graph,
            trans,
        )
    }

    /// 画像を拡大か縮小し、中心が`position`になるように描きます。`DrawExtendGraph3D`に当たります。
    ///
    /// `rate`は、横と縦の拡大率です。
    #[doc(alias = "DrawExtendGraph3D")]
    pub fn draw_extend_graph_3d<T: Real>(
        &self,
        position: Vector3<T>,
        rate: (f64, f64),
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        self.enter();
        check_finite("rate", [rate.0, rate.1])?;
        let style = RotaGraph3dStyle {
            rate,
            ..Default::default()
        };
        self.draw_rota("position, rate", position, &style, graph, trans)
    }

    /// 画像を拡大、回転、反転して描きます。`DrawRotaGraph3D`と`DrawRota2Graph3D`に当たります。
    ///
    /// 拡大率が1なら、画像の1画素が、3D空間の長さの1になります。
    #[doc(alias = "DrawRotaGraph3D")]
    #[doc(alias = "DrawRota2Graph3D")]
    pub fn draw_rota_graph_3d<T: Real>(
        &self,
        position: Vector3<T>,
        style: &RotaGraph3dStyle,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        self.draw_rota("position, style", position, style, graph, trans)
    }

    /// `name`は、位置と大きさを決める引数の名前。
    fn draw_rota<T: Real>(
        &self,
        name: &'static str,
        position: Vector3<T>,
        style: &RotaGraph3dStyle,
        graph: &Graph,
        trans: bool,
    ) -> Result<(), Error> {
        self.enter();
        let position = check_position("position", position)?;
        let RotaGraph3dStyle {
            center,
            rate,
            angle,
            reverse_x,
            reverse_y,
        } = *style;
        let (width, height) = self.graph_size_f(graph)?;
        let (center_x, center_y) = center.unwrap_or((width / 2.0, height / 2.0));
        check_finite("style", [center_x, center_y])?;
        check_finite("style", [rate.0, rate.1, angle])?;
        let board = Board {
            left_bottom: (-f64::from(center_x) * rate.0, -f64::from(center_y) * rate.1),
            size: (f64::from(width) * rate.0, f64::from(height) * rate.1),
            angle,
            reverse: (reverse_x, reverse_y),
        };
        self.polygon_painter(Some(graph))?
            .draw_board(name, position, board, trans)
    }
}
