//! 線、箱、円、楕円、三角形、四角形、角の丸い四角形、点の描画。

mod mesh;
mod raster;

use std::{ops::Range, rc::Rc};

use dxrust_core::{ColorU8, Error as CoreError};
use windows::Win32::Graphics::{
    Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE,
        D3D11_SUBRESOURCE_DATA,
        D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_IMMUTABLE,
        ID3D11ShaderResourceView,
    },
    Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
};

use self::{
    mesh::{Mesh, MeshVertex, Style},
    raster::{PixelBox, Rounded},
};
use super::{
    Graphics,
    batch::{Topology, Vertex},
    state::DrawSetting,
    transform::{IDENTITY_2D, Matrix2d},
};
use crate::{
    Dx,
    Error,
    GraphicsError,
    Rect,
    error::{OsResultExt as _, required},
};

/// 図形を塗りつぶすか、枠の線だけを描くかです。DxLibの`FillFlag`と`LineThickness`に当たります。
///
/// `T`は、線の太さの型です。縁を滑らかにしない図形では`u32`、滑らかにする図形では`f32`です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[doc(alias = "FillFlag")]
#[doc(alias = "LineThickness")]
pub enum ShapeStyle<T = u32> {
    /// 塗りつぶします。
    Fill,
    /// 枠の線だけを、指定した太さで描きます。1より小さい太さは、1として扱います。
    Line(T),
}

/// [`Dx::draw_pixel_set`]で描く点です。DxLibの`POINTDATA`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[doc(alias = "POINTDATA")]
pub struct PointData {
    /// 座標。
    pub position: (i32, i32),
    /// 色と不透明度。
    pub color: ColorU8,
}

/// [`Dx::draw_line_set`]で描く線です。DxLibの`LINEDATA`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[doc(alias = "LINEDATA")]
pub struct LineData {
    /// 始点の座標。
    pub start: (i32, i32),
    /// 終点の座標。
    pub end: (i32, i32),
    /// 色と不透明度。
    pub color: ColorU8,
}

/// [`Dx::draw_box_set`]で描く矩形です。DxLibの`RECTDATA`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[doc(alias = "RECTDATA")]
pub struct RectData {
    /// 塗りつぶす範囲。
    pub rect: Rect,
    /// 色と不透明度。
    pub color: ColorU8,
}

/// 円の周りに置く点の数の範囲。上限は、原典の`CIRCLE_MAX_POSNUM`と同じ。
const CIRCLE_POSNUM: (u32, u32) = (3, 256);

/// 角の丸い四角形の、1つの角に置く点の数の範囲。原典と同じ。
const ROUND_RECT_POSNUM: (u32, u32) = (2, 64);

/// 図形に使う画像の大きさ。左半分は縁の不透明度、右半分は1から引いた値になる。
const TEXTURE_SIZE: (u32, u32) = (4, 2);

/// 図形に使う画像の、画素ごとの不透明度。
const TEXTURE_ALPHA: [u8; 8] = [
    0, 0, 255, 255, //
    0, 255, 255, 0,
];

/// 図形に使う画像。画素の中心の間を線形に補間して、縁を滑らかにする。
#[derive(Clone)]
pub(super) struct ShapeTextures {
    /// 色が白の画像。
    straight: ID3D11ShaderResourceView,
    /// 色にも不透明度を掛けた画像。
    premul: ID3D11ShaderResourceView,
}

impl ShapeTextures {
    fn new(graphics: &Graphics) -> Result<Self, GraphicsError> {
        Ok(Self {
            straight: create_texture(graphics, |alpha| [255, 255, 255, alpha])?,
            premul: create_texture(graphics, |alpha| [alpha; 4])?,
        })
    }
}

fn create_texture(
    graphics: &Graphics,
    pixel: impl Fn(u8) -> [u8; 4],
) -> Result<ID3D11ShaderResourceView, GraphicsError> {
    let pixels = TEXTURE_ALPHA.map(pixel);
    let (width, height) = TEXTURE_SIZE;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: size_of::<[u8; 4]>() as u32 * width,
        SysMemSlicePitch: 0,
    };
    let device = &graphics.device.device;
    let mut texture = None;
    let mut view = None;
    // SAFETY: `pixels`は、`desc`の大きさと形式の画素をすべて含み、呼び出しの間有効である。
    // ビューは、同じデバイスで作り、シェーダーから参照できる設定にしたテクスチャに作る。
    unsafe {
        device
            .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
            .os("CreateTexture2D")?;
        let texture = required(texture, "CreateTexture2D")?;
        device
            .CreateShaderResourceView(&texture, None, Some(&mut view))
            .os("CreateShaderResourceView")?;
    }
    Ok(required(view, "CreateShaderResourceView")?)
}

/// 縁の割合に対応する、画像の座標。どの角も画素の中心になる。
fn texture_position(coverage: [f64; 2], inverse: bool) -> [f32; 2] {
    let left = if inverse { 2.5 } else { 0.5 };
    [
        ((left + coverage[0]) / f64::from(TEXTURE_SIZE.0)) as f32,
        ((0.5 + coverage[1]) / f64::from(TEXTURE_SIZE.1)) as f32,
    ]
}

/// 図形を描くために集めたもの。
struct Painter {
    graphics: Rc<Graphics>,
    textures: ShapeTextures,
    setting: DrawSetting,
}

impl Painter {
    /// 縁を滑らかにせずに描く。
    fn draw_solid(
        &self,
        topology: Topology,
        points: impl IntoIterator<Item = ([f32; 2], ColorU8)>,
    ) -> Result<(), Error> {
        let white = texture_position([1.0; 2], false);
        let vertices: Vec<_> = points
            .into_iter()
            .map(|(position, color)| Vertex::new(position, white, color))
            .collect();
        let state = self.setting.solid_state(topology);
        Ok(self
            .graphics
            .draw_vertices(&state, &self.textures.straight, &vertices)?)
    }

    fn draw_boxes(
        &self,
        boxes: impl IntoIterator<Item = PixelBox>,
        color: ColorU8,
    ) -> Result<(), Error> {
        self.draw_colored_boxes(boxes.into_iter().map(|rect| (rect, color)))
    }

    fn draw_colored_boxes(
        &self,
        boxes: impl IntoIterator<Item = (PixelBox, ColorU8)>,
    ) -> Result<(), Error> {
        let clip = self.clip_size();
        self.draw_solid(
            Topology::Triangles,
            boxes
                .into_iter()
                .filter_map(|(rect, color)| {
                    let Some((width, height)) = clip else {
                        return Some((rect, color));
                    };
                    let rect = PixelBox {
                        left: rect.left.max(0),
                        top: rect.top.max(0),
                        right: rect.right.min(width),
                        bottom: rect.bottom.min(height),
                    };
                    (rect.left < rect.right && rect.top < rect.bottom).then_some((rect, color))
                })
                .flat_map(|(rect, color)| {
                    let color = self.setting.shape_color(color);
                    box_points(rect).map(|point| (point, color))
                }),
        )
    }

    /// 太さが1画素の線を描く。
    fn draw_lines(
        &self,
        lines: impl IntoIterator<Item = ((i32, i32), (i32, i32))>,
        color: ColorU8,
    ) -> Result<(), Error> {
        let color = self.setting.shape_color(color);
        self.draw_solid(
            Topology::Lines,
            lines
                .into_iter()
                .flat_map(|(start, end)| line_points(start, end))
                .map(|point| (point, color)),
        )
    }

    /// 縁を滑らかにして描く。`opacity`は、不透明度に掛ける値。
    fn draw_smooth(&self, mesh: &Mesh, opacity: f64, color: ColorU8) -> Result<(), Error> {
        let mut setting = self.setting.smooth_setting();
        let mut color = setting.shape_color(color);
        color.a = (f64::from(color.a) * opacity).round() as u8;
        color = setting.move_add_color(color);
        let texture = if setting.needs_premul_edge() {
            &self.textures.premul
        } else {
            &self.textures.straight
        };
        let vertices: Vec<_> = mesh
            .0
            .iter()
            .map(|vertex| {
                let MeshVertex {
                    position,
                    coverage,
                    inverse,
                } = *vertex;
                Vertex::new(
                    position.map(|value| value as f32),
                    texture_position(coverage, inverse),
                    color,
                )
            })
            .collect();
        Ok(self
            .graphics
            .draw_vertices(&setting.smooth_state(), texture, &vertices)?)
    }

    fn draw_rounded(&self, shape: &Rounded, color: ColorU8) -> Result<(), Error> {
        self.draw_boxes(shape.boxes(self.visible_rows()), color)
    }

    /// 画面に映りうる行。変換行列があれば、変換する前の座標で表す。
    fn visible_rows(&self) -> Range<i64> {
        let size = self.graphics.target.borrow().screen.size();
        visible_rows(&self.setting.transform_2d, size)
    }

    /// 画面の大きさ。変換行列がなければ、この範囲の外を先に切り取る。変換行列があれば`None`。
    ///
    /// Direct3Dに切り取らせると、画面よりはるかに大きい図形で、丸めの誤差のために縁がずれる。
    fn clip_size(&self) -> Option<(i64, i64)> {
        (self.setting.transform_2d == IDENTITY_2D).then(|| {
            let (width, height) = self.graphics.target.borrow().screen.size();
            (width.into(), height.into())
        })
    }
}

/// `matrix`で変換すると、`size`の画面に映りうる行。求められなければ、すべての行。
fn visible_rows(matrix: &Matrix2d, (width, height): (u32, u32)) -> Range<i64> {
    const ALL: Range<i64> = i64::MIN / 4..i64::MAX / 4;
    // 画面の4つの角を、変換する前の座標に戻す。逆行列の代わりに余因子行列を使う。倍率は、後で割ると消える。
    let [x, y, origin] = matrix.map(|row| row.map(f64::from));
    let cross =
        |[a, b, c]: [f64; 3], [d, e, f]: [f64; 3]| [b * f - c * e, c * d - a * f, a * e - b * d];
    let (row_y, row_w) = (cross(origin, x), cross(x, y));
    let [width, height] = [width, height].map(f64::from);
    let corners = [[0.0, 0.0], [width, 0.0], [0.0, height], [width, height]].map(|[x, y]| {
        let dot = |[a, b, c]: [f64; 3]| a * x + b * y + c;
        (dot(row_y), dot(row_w))
    });
    // 符号がそろっていなければ、画面の中に、無限に遠い点がある。
    if !(corners.iter().all(|corner| corner.1 > 0.0) || corners.iter().all(|corner| corner.1 < 0.0))
    {
        return ALL;
    }
    let rows = corners.map(|(y, w)| y / w);
    if !rows.iter().all(|row| row.is_finite()) {
        return ALL;
    }
    let start = rows.into_iter().fold(f64::INFINITY, f64::min);
    let end = rows.into_iter().fold(f64::NEG_INFINITY, f64::max);
    // 計算の誤差の分だけ広げる。画素の数より小さい誤差なら、結果は変わらない。
    let margin = 1.0 + (start.abs().max(end.abs())) * 1e-6;
    let clamp = |row: f64| (row as i64).clamp(ALL.start, ALL.end);
    clamp((start - margin).floor())..clamp((end + margin).ceil())
}

/// 矩形を作る2つの三角形の頂点。
fn box_points(rect: PixelBox) -> [[f32; 2]; 6] {
    let [left, top, right, bottom] =
        [rect.left, rect.top, rect.right, rect.bottom].map(|value| value as f32);
    [
        [left, top],
        [right, top],
        [left, bottom],
        [left, bottom],
        [right, top],
        [right, bottom],
    ]
}

/// 太さが1画素の線の頂点。始点と終点が同じなら、何も描かれない。
fn line_points(start: (i32, i32), end: (i32, i32)) -> [[f32; 2]; 2] {
    let center = |(x, y): (i32, i32)| [x as f32 + 0.5, y as f32 + 0.5];
    let mut points = [center(start), center(end)];
    // 画素の中心ちょうどで終わる縦と横の線は、終点の画素を描くかがはっきりしない。原典と同じく、
    // 始点の側に少しずらして、終点の画素を描かないようにする。
    let shift = |start: i32, end: i32| if start < end { -0.1 } else { 0.1 };
    if start.0 == end.0 && start.1 != end.1 {
        points
            .iter_mut()
            .for_each(|p| p[1] += shift(start.1, end.1));
    } else if start.1 == end.1 && start.0 != end.0 {
        points
            .iter_mut()
            .for_each(|p| p[0] += shift(start.0, end.0));
    }
    points
}

/// 太い縦か横の線の範囲。
fn thick_line_box((x1, y1): (i32, i32), (x2, y2): (i32, i32), thickness: u32) -> Option<PixelBox> {
    let half = i64::from(thickness / 2);
    let mut rect = PixelBox {
        left: x1.min(x2).into(),
        top: y1.min(y2).into(),
        right: x1.max(x2).into(),
        bottom: y1.max(y2).into(),
    };
    if x1 == x2 {
        rect.left -= half;
        rect.right = rect.left + i64::from(thickness);
    } else if y1 == y2 {
        rect.top -= half;
        rect.bottom = rect.top + i64::from(thickness);
    } else {
        return None;
    }
    Some(rect)
}

/// 太い傾いた線を作る2つの三角形の頂点。
fn slanted_line_points(start: (i32, i32), end: (i32, i32), thickness: u32) -> [[f32; 2]; 6] {
    let [x1, y1, x2, y2] = [start.0, start.1, end.0, end.1].map(f64::from);
    let (x, y) = (y2 - y1, x1 - x2);
    let scale = f64::from(thickness) / 2.0 / x.hypot(y);
    let (x, y) = (x * scale, y * scale);
    [
        [x1 + x, y1 + y],
        [x2 + x, y2 + y],
        [x1 - x, y1 - y],
        [x1 - x, y1 - y],
        [x2 + x, y2 + y],
        [x2 - x, y2 - y],
    ]
    .map(|point| point.map(|value| value as f32))
}

/// 四角形を2つの三角形に分ける。へこんだ角があれば、その角を通る対角線で分ける。
fn split_quadrangle(points: [(i32, i32); 4]) -> [(i32, i32); 6] {
    let turn = |i: usize| {
        let [a, b, c] = [i + 3, i, i + 1].map(|i| {
            let (x, y) = points[i % 4];
            (i128::from(x), i128::from(y))
        });
        ((b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0)).signum()
    };
    let turns = [0, 1, 2, 3].map(turn);
    // へこんだ角では、曲がる向きがほかの3つの角と逆になる。
    let total: i128 = turns.iter().sum();
    let [a, b, c, d] = points;
    if total.abs() == 2 && [turns[0], turns[2]].contains(&-total.signum()) {
        [a, b, c, c, d, a]
    } else {
        [a, b, d, c, d, b]
    }
}

fn pixel_box(rect: Rect) -> PixelBox {
    let Rect {
        left,
        top,
        right,
        bottom,
    } = rect.adjust();
    PixelBox {
        left: left.into(),
        top: top.into(),
        right: right.into(),
        bottom: bottom.into(),
    }
}

/// 枠の線だけを描くときの、線を分けた矩形。
fn box_frame(rect: PixelBox, thickness: u32) -> Vec<PixelBox> {
    let thickness = i64::from(thickness.max(1));
    // 線の中心を、`rect`の縁の画素に合わせる。太さが偶数なら、内側を1画素太くする。
    let outside = (thickness - 1) / 2;
    let inside = thickness - outside;
    let grow = |size: i64| PixelBox {
        left: rect.left - size,
        top: rect.top - size,
        right: rect.right + size,
        bottom: rect.bottom + size,
    };
    raster::frame(grow(outside), grow(-inside))
}

fn check_finite<const N: usize>(name: &'static str, values: [f32; N]) -> Result<(), CoreError> {
    if values.iter().all(|value| value.is_finite()) {
        Ok(())
    } else {
        Err(CoreError::invalid_argument(name, "有限の値にしてください"))
    }
}

fn check_style(style: ShapeStyle<f32>) -> Result<Style, CoreError> {
    Ok(match style {
        ShapeStyle::Fill => Style::Fill,
        ShapeStyle::Line(thickness) => {
            check_finite("style", [thickness])?;
            Style::line(thickness)
        }
    })
}

fn to_f64((x, y): (f32, f32)) -> [f64; 2] {
    [x.into(), y.into()]
}

/// 小数の座標を、縁を滑らかにしない図形の座標にする。
fn truncate((x, y): (f32, f32)) -> (i32, i32) {
    (x as i32, y as i32)
}

impl Graphics {
    fn shape_textures(&self) -> Result<ShapeTextures, GraphicsError> {
        if let Some(textures) = &*self.shape_textures.borrow() {
            return Ok(textures.clone());
        }
        let textures = ShapeTextures::new(self)?;
        self.shape_textures.replace(Some(textures.clone()));
        Ok(textures)
    }
}

/// 図形の描画の関数です。
///
/// どの関数も、[`Dx::set_draw_blend_mode`]、[`Dx::set_draw_bright`]、[`Dx::set_draw_area`]、
/// [`Dx::set_transform_to_2d`]などの設定に従います。`color`のアルファは不透明度で、
/// [`Dx::set_draw_blend_mode`]の`param`と掛け合わせます。[`BlendMode::NoBlend`](crate::BlendMode::NoBlend)
/// (既定値)では、混ぜずに、色とアルファを書き込みます。
///
/// 名前が`_aa`で終わる関数は、縁を滑らかにします(アンチエイリアス)。縁の画素では、図形に入る割合を不透明度に
/// 掛けます。[`BlendMode::NoBlend`](crate::BlendMode::NoBlend)でもアルファブレンドで描きます。
/// 小数の座標を使えます。画素(x, y)の範囲は、xからx + 1、yからy + 1です。
/// [`BlendMode::SrcColor`](crate::BlendMode::SrcColor)のように描画先の色を残さない方法では、縁が黒に近付きます。
///
/// # Errors
///
/// 描画を使わない設定のときと、描画の資源を作れないときに、[`Error::Graphics`]を返します。
/// 描画はまとめて行うため、先に呼んだ描画の失敗を返すことがあります。このときは、図形も描きません。
/// 名前が`_aa`で終わる関数は、座標、半径、太さ、角度のどれかが無限大か非数のときに、
/// [`CoreError::InvalidArgument`]を返します。
impl Dx {
    fn painter(&self) -> Result<Painter, Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        Ok(Painter {
            textures: graphics.shape_textures()?,
            graphics,
            setting: inner.graphics.draw_setting.get(),
        })
    }

    /// 線を描きます。`DrawLine`に当たります。
    ///
    /// 終点の画素は描きません。始点と終点が同じなら、何も描きません。
    /// `thickness`が1以下なら、太さが1画素の線になります。このときは、[`Dx::set_transform_to_2d`]で
    /// 拡大しても、太さは変わりません。
    ///
    /// `thickness`が2以上の縦と横の線は、線の画素を中心にした矩形になり、始点と終点のうち座標が大きい方の
    /// 画素を含みません。太さが偶数なら、左か上に1画素太くなります。傾いた線は、`start`と`end`の画素の
    /// 左上の角を結ぶ線を中心にした四角形になります。
    pub fn draw_line(
        &self,
        start: (i32, i32),
        end: (i32, i32),
        color: ColorU8,
        thickness: u32,
    ) -> Result<(), Error> {
        let painter = self.painter()?;
        if thickness <= 1 {
            return painter.draw_lines([(start, end)], color);
        }
        if let Some(rect) = thick_line_box(start, end, thickness) {
            return painter.draw_boxes([rect], color);
        }
        let color = painter.setting.shape_color(color);
        painter.draw_solid(
            Topology::Triangles,
            slanted_line_points(start, end, thickness).map(|point| (point, color)),
        )
    }

    /// 縁の滑らかな線を描きます。`DrawLineAA`に当たります。
    ///
    /// `start`と`end`の画素の中心を結ぶ線を中心にします。[`Dx::draw_line`]と同じ画素を描くように、
    /// 両端を、`end`から`start`への向きに半画素ずらします。1より小さい`thickness`は、1として扱います。
    /// 長さが1画素より短い線は描きません。
    pub fn draw_line_aa(
        &self,
        start: (f32, f32),
        end: (f32, f32),
        color: ColorU8,
        thickness: f32,
    ) -> Result<(), Error> {
        self.enter();
        check_finite("start, end", [start.0, start.1, end.0, end.1])?;
        check_finite("thickness", [thickness])?;
        let painter = self.painter()?;
        let half = f64::from(thickness).max(1.0) / 2.0;
        match Mesh::line(to_f64(start), to_f64(end), half) {
            Some(mesh) => painter.draw_smooth(&mesh, 1.0, color),
            None => Ok(()),
        }
    }

    /// 矩形を描きます。`DrawBox`、`DrawFillBox`、`DrawLineBox`に当たります。
    ///
    /// [`Rect`]の右と下の辺は、矩形に含みません。左右や上下が逆なら、入れ替えます。幅か高さが0なら、
    /// 何も描きません。
    ///
    /// 枠の線は、太さが1なら矩形の内側に接します。太さが2以上なら、内側、外側の順に1画素ずつ太くなります。
    #[doc(alias = "DrawFillBox")]
    #[doc(alias = "DrawLineBox")]
    pub fn draw_box(&self, rect: Rect, color: ColorU8, style: ShapeStyle) -> Result<(), Error> {
        let painter = self.painter()?;
        let rect = pixel_box(rect);
        if rect.left == rect.right || rect.top == rect.bottom {
            return Ok(());
        }
        match style {
            ShapeStyle::Fill => painter.draw_boxes([rect], color),
            ShapeStyle::Line(thickness) => painter.draw_boxes(box_frame(rect, thickness), color),
        }
    }

    /// 縁の滑らかな矩形を描きます。`DrawBoxAA`に当たります。
    ///
    /// `corner1`と`corner2`は、向かい合う2つの角です。幅か高さが0なら、何も描きません。
    /// 枠の線の中心は、矩形の縁から半画素だけ内側です。
    pub fn draw_box_aa(
        &self,
        corner1: (f32, f32),
        corner2: (f32, f32),
        color: ColorU8,
        style: ShapeStyle<f32>,
    ) -> Result<(), Error> {
        self.enter();
        check_finite(
            "corner1, corner2",
            [corner1.0, corner1.1, corner2.0, corner2.1],
        )?;
        let style = check_style(style)?;
        let painter = self.painter()?;
        match Mesh::rect(to_f64(corner1), to_f64(corner2), style) {
            Some((mesh, opacity)) => painter.draw_smooth(&mesh, opacity, color),
            None => Ok(()),
        }
    }

    /// 円を描きます。`DrawCircle`に当たります。
    ///
    /// `center`の画素を中心に、`2 * r + 1`画素の幅になります。`r`が負なら、何も描きません。
    /// 太さが2以上の枠の線は、外側、内側の順に1画素ずつ太くなります。
    pub fn draw_circle(
        &self,
        center: (i32, i32),
        r: i32,
        color: ColorU8,
        style: ShapeStyle,
    ) -> Result<(), Error> {
        let painter = self.painter()?;
        if r < 0 {
            return Ok(());
        }
        painter.draw_rounded(&ellipse(center, (r, r), style), color)
    }

    /// 縁の滑らかな円を描きます。`DrawCircleAA`に当たります。
    ///
    /// 円の周りに等しい間隔で置いた`posnum`個の点を、直線で結びます。`posnum`は、3から256に収めます。
    /// `angle`は、最初の点を置く角度(ラジアン)で、0なら右、増えると時計回りに動きます。
    /// `posnum`を小さくすると、正多角形を描けます。
    ///
    /// `center`の画素の中心を円の中心にし、塗りつぶす円の半径を`r + 0.5`、枠の線の中心の半径を`r`にします。
    /// `r`が負なら、何も描きません。
    pub fn draw_circle_aa(
        &self,
        center: (f32, f32),
        r: f32,
        posnum: u32,
        angle: f64,
        color: ColorU8,
        style: ShapeStyle<f32>,
    ) -> Result<(), Error> {
        self.enter();
        if !angle.is_finite() {
            return Err(CoreError::invalid_argument("angle", "有限の値にしてください").into());
        }
        self.draw_ellipse_aa(center, (r, r), posnum, angle, color, style)
    }

    /// 楕円を描きます。`DrawOval`に当たります。
    ///
    /// `radius`は、横と縦の半径です。`center`の画素を中心に、幅は`2 * radius.0 + 1`画素、高さは
    /// `2 * radius.1 + 1`画素になります。どちらかの半径が0以下なら、何も描きません。
    /// 太さが2以上の枠の線は、外側、内側の順に1画素ずつ太くなります。
    pub fn draw_oval(
        &self,
        center: (i32, i32),
        radius: (i32, i32),
        color: ColorU8,
        style: ShapeStyle,
    ) -> Result<(), Error> {
        let painter = self.painter()?;
        if radius.0 <= 0 || radius.1 <= 0 {
            return Ok(());
        }
        painter.draw_rounded(&ellipse(center, radius, style), color)
    }

    /// 縁の滑らかな楕円を描きます。`DrawOvalAA`に当たります。
    ///
    /// `radius`は、横と縦の半径です。どちらかの半径が負なら、何も描きません。
    /// ほかは、`angle`が0の[`Dx::draw_circle_aa`]と同じです。
    pub fn draw_oval_aa(
        &self,
        center: (f32, f32),
        radius: (f32, f32),
        posnum: u32,
        color: ColorU8,
        style: ShapeStyle<f32>,
    ) -> Result<(), Error> {
        self.draw_ellipse_aa(center, radius, posnum, 0.0, color, style)
    }

    fn draw_ellipse_aa(
        &self,
        center: (f32, f32),
        radius: (f32, f32),
        posnum: u32,
        angle: f64,
        color: ColorU8,
        style: ShapeStyle<f32>,
    ) -> Result<(), Error> {
        self.enter();
        check_finite("center", [center.0, center.1])?;
        check_finite("radius", [radius.0, radius.1])?;
        let style = check_style(style)?;
        let painter = self.painter()?;
        if radius.0 < 0.0 || radius.1 < 0.0 {
            return Ok(());
        }
        let [x, y] = to_f64(center);
        let posnum = posnum.clamp(CIRCLE_POSNUM.0, CIRCLE_POSNUM.1) as usize;
        match Mesh::ellipse([x + 0.5, y + 0.5], to_f64(radius), posnum, angle, style) {
            Some(mesh) => painter.draw_smooth(&mesh, 1.0, color),
            None => Ok(()),
        }
    }

    /// 矩形に収まる円か楕円を描きます。`DrawOval_Rect`に当たります。
    ///
    /// `fill`が`true`なら塗りつぶし、`false`なら太さが1画素の枠の線だけを描きます。
    /// [`Rect`]の右と下の辺は、範囲に含みません。[`Rect::is_empty`]が`true`なら、何も描きません。
    pub fn draw_oval_rect(&self, rect: Rect, color: ColorU8, fill: bool) -> Result<(), Error> {
        let painter = self.painter()?;
        if rect.is_empty() {
            return Ok(());
        }
        let shape = Rounded::in_box(pixel_box(rect), (i64::MAX, i64::MAX), fill);
        painter.draw_rounded(&shape, color)
    }

    /// 三角形を描きます。`DrawTriangle`に当たります。
    ///
    /// `fill`が`true`なら塗りつぶし、`false`なら太さが1画素の枠の線だけを描きます。
    ///
    /// 塗りつぶす範囲は、頂点の画素の左上の角を結ぶ三角形で、中心がこの範囲に入る画素を描きます。
    /// 枠の線は、頂点の画素を、`points`の順に[`Dx::draw_line`]で結んだものと同じです。
    pub fn draw_triangle(
        &self,
        points: [(i32, i32); 3],
        color: ColorU8,
        fill: bool,
    ) -> Result<(), Error> {
        let painter = self.painter()?;
        if !fill {
            let [a, b, c] = points;
            return painter.draw_lines([(a, b), (b, c), (c, a)], color);
        }
        let color = painter.setting.shape_color(color);
        painter.draw_solid(
            Topology::Triangles,
            points.map(|(x, y)| ([x as f32, y as f32], color)),
        )
    }

    /// 縁の滑らかな三角形を描きます。`DrawTriangleAA`に当たります。
    ///
    /// 枠の線の中心は、三角形の縁から半画素だけ内側です。
    ///
    /// 内側に収まる円の直径が1画素より小さい三角形は、枠も塗りつぶしも、座標の小数点以下を切り捨て、
    /// [`Dx::draw_triangle`]と同じように描きます。
    pub fn draw_triangle_aa(
        &self,
        points: [(f32, f32); 3],
        color: ColorU8,
        style: ShapeStyle<f32>,
    ) -> Result<(), Error> {
        self.enter();
        for (x, y) in points {
            check_finite("points", [x, y])?;
        }
        let smooth_style = check_style(style)?;
        let painter = self.painter()?;
        match Mesh::polygon(&points.map(to_f64), smooth_style) {
            Some((mesh, opacity)) => painter.draw_smooth(&mesh, opacity, color),
            None => self.draw_triangle(
                points.map(truncate),
                color,
                matches!(style, ShapeStyle::Fill),
            ),
        }
    }

    /// 四角形を描きます。`DrawQuadrangle`に当たります。
    ///
    /// `points`は、4つの角を、縁に沿った順に並べたものです。
    /// `fill`が`true`なら塗りつぶし、`false`なら太さが1画素の枠の線だけを描きます。
    /// 塗りつぶす範囲と枠の線は、[`Dx::draw_triangle`]と同じように決めます。へこんだ四角形も描けます。
    pub fn draw_quadrangle(
        &self,
        points: [(i32, i32); 4],
        color: ColorU8,
        fill: bool,
    ) -> Result<(), Error> {
        let painter = self.painter()?;
        if !fill {
            let [a, b, c, d] = points;
            return painter.draw_lines([(a, b), (b, c), (c, d), (d, a)], color);
        }
        let color = painter.setting.shape_color(color);
        painter.draw_solid(
            Topology::Triangles,
            split_quadrangle(points).map(|(x, y)| ([x as f32, y as f32], color)),
        )
    }

    /// 縁の滑らかな四角形を描きます。`DrawQuadrangleAA`に当たります。
    ///
    /// `points`は、4つの角を、縁に沿った順に並べたものです。
    /// 枠の線の中心は、四角形の縁から半画素だけ内側です。
    ///
    /// 幅か高さが1画素より小さい長方形は、[`Dx::draw_box_aa`]と同じように、1画素に広げて薄くします。
    /// ほかの四角形のうち、内側に収まる円の直径が1画素より小さい四角形、点が重なる四角形、辺が交差する四角形は、枠も塗りつぶしも、
    /// 座標の小数点以下を切り捨て、[`Dx::draw_quadrangle`]と同じように描きます。
    pub fn draw_quadrangle_aa(
        &self,
        points: [(f32, f32); 4],
        color: ColorU8,
        style: ShapeStyle<f32>,
    ) -> Result<(), Error> {
        self.enter();
        for (x, y) in points {
            check_finite("points", [x, y])?;
        }
        let smooth_style = check_style(style)?;
        let painter = self.painter()?;
        match Mesh::polygon(&points.map(to_f64), smooth_style) {
            Some((mesh, opacity)) => painter.draw_smooth(&mesh, opacity, color),
            None => self.draw_quadrangle(
                points.map(truncate),
                color,
                matches!(style, ShapeStyle::Fill),
            ),
        }
    }

    /// 角の丸い四角形を描きます。`DrawRoundRect`に当たります。
    ///
    /// `radius`は、角の横と縦の半径です。1より小さい半径は1に、幅か高さの半分を超える半径は半分にします。
    /// `fill`が`true`なら塗りつぶし、`false`なら太さが1画素の枠の線だけを描きます。
    ///
    /// [`Rect`]の右と下の辺は、範囲に含みません。左右や上下が逆なら、入れ替えます。幅か高さが0なら、
    /// 何も描きません。
    pub fn draw_round_rect(
        &self,
        rect: Rect,
        radius: (i32, i32),
        color: ColorU8,
        fill: bool,
    ) -> Result<(), Error> {
        let painter = self.painter()?;
        let rect = rect.adjust();
        if rect.is_empty() {
            return Ok(());
        }
        let radius = (radius.0.max(1).into(), radius.1.max(1).into());
        painter.draw_rounded(&Rounded::in_box(pixel_box(rect), radius, fill), color)
    }

    /// 縁の滑らかな、角の丸い四角形を描きます。`DrawRoundRectAA`に当たります。
    ///
    /// `corner1`と`corner2`は、囲む矩形の向かい合う2つの角です。幅か高さが0なら、何も描きません。
    /// `radius`は、角の横と縦の半径です。0以下の半径は1に、幅か高さの半分を超える半径は半分にします。
    /// [`Dx::draw_round_rect`]と形がそろうように、円弧の半径は`radius`より半画素だけ大きくします。
    /// 角ごとに、円弧の両端を含む`posnum`個の点を直線で結びます。`posnum`は、2から64に収めます。
    /// 枠の線の中心は、縁から半画素だけ内側です。
    pub fn draw_round_rect_aa(
        &self,
        corner1: (f32, f32),
        corner2: (f32, f32),
        radius: (f32, f32),
        posnum: u32,
        color: ColorU8,
        style: ShapeStyle<f32>,
    ) -> Result<(), Error> {
        self.enter();
        check_finite(
            "corner1, corner2",
            [corner1.0, corner1.1, corner2.0, corner2.1],
        )?;
        check_finite("radius", [radius.0, radius.1])?;
        let style = check_style(style)?;
        let painter = self.painter()?;
        let radius = to_f64(radius).map(|radius| if radius <= 0.0 { 1.0 } else { radius });
        let posnum = posnum.clamp(ROUND_RECT_POSNUM.0, ROUND_RECT_POSNUM.1) as usize;
        match Mesh::round_rect(to_f64(corner1), to_f64(corner2), radius, posnum, style) {
            Some((mesh, opacity)) => painter.draw_smooth(&mesh, opacity, color),
            None => Ok(()),
        }
    }

    /// 1画素の点を描きます。`DrawPixel`に当たります。
    ///
    /// [`Dx::set_transform_to_2d`]で拡大しても、大きさは1画素のままです。
    pub fn draw_pixel(&self, position: (i32, i32), color: ColorU8) -> Result<(), Error> {
        self.draw_pixel_set(&[PointData { position, color }])
    }

    /// 点をまとめて描きます。`DrawPixelSet`に当たります。
    ///
    /// 1つずつ[`Dx::draw_pixel`]で描くのと同じ結果になります。
    pub fn draw_pixel_set(&self, points: &[PointData]) -> Result<(), Error> {
        let painter = self.painter()?;
        let clip = painter.clip_size();
        painter.draw_solid(
            Topology::Points,
            points
                .iter()
                .filter(
                    |PointData {
                         position: (x, y), ..
                     }| {
                        clip.is_none_or(|(width, height)| {
                            (0..width).contains(&i64::from(*x))
                                && (0..height).contains(&i64::from(*y))
                        })
                    },
                )
                .map(|&PointData { position, color }| {
                    // 変換行列の計算の誤差で隣の画素に移らないように、画素の中心に置く。
                    let (x, y) = position;
                    (
                        [x as f32 + 0.5, y as f32 + 0.5],
                        painter.setting.shape_color(color),
                    )
                }),
        )
    }

    /// 太さが1画素の線をまとめて描きます。`DrawLineSet`に当たります。
    ///
    /// 1本ずつ、太さが1の[`Dx::draw_line`]で描くのと同じ結果になります。
    pub fn draw_line_set(&self, lines: &[LineData]) -> Result<(), Error> {
        let painter = self.painter()?;
        painter.draw_solid(
            Topology::Lines,
            lines.iter().flat_map(|&LineData { start, end, color }| {
                let color = painter.setting.shape_color(color);
                line_points(start, end).map(|point| (point, color))
            }),
        )
    }

    /// 塗りつぶした矩形をまとめて描きます。`DrawBoxSet`に当たります。
    ///
    /// 1つずつ[`ShapeStyle::Fill`]の[`Dx::draw_box`]で描くのと同じ結果になります。
    pub fn draw_box_set(&self, boxes: &[RectData]) -> Result<(), Error> {
        self.painter()?.draw_colored_boxes(
            boxes
                .iter()
                .map(|&RectData { rect, color }| (pixel_box(rect), color)),
        )
    }
}

fn ellipse(center: (i32, i32), radius: (i32, i32), style: ShapeStyle) -> Rounded {
    let thickness = match style {
        ShapeStyle::Fill => None,
        ShapeStyle::Line(thickness) => Some(thickness),
    };
    Rounded::ellipse(center, (radius.0.into(), radius.1.into()), thickness)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Range<i64> = i64::MIN / 4..i64::MAX / 4;

    /// 変換した後の画面の上端と下端に当たる行を、過不足なく含むことを確かめる。
    #[track_caller]
    fn assert_rows(matrix: Matrix2d, (first, last): (i64, i64)) {
        let rows = visible_rows(&matrix, (320, 240));
        assert!(rows.start <= first && rows.end >= last, "{rows:?}");
        assert!(
            rows.start >= first - 3 && rows.end <= last + 3,
            "{rows:?}が広すぎる"
        );
    }

    #[test]
    fn 画面に映る行を変換する前の座標で求める() {
        assert_rows(IDENTITY_2D, (0, 240));
        // 平行移動、拡大、上下の反転。
        assert_rows(
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [7.0, -50.0, 1.0]],
            (50, 290),
        );
        assert_rows(
            [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 1.0]],
            (0, 120),
        );
        assert_rows(
            [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 100.0, 1.0]],
            (-140, 100),
        );
        // XとYの入れ替え。画面の横幅に当たる。
        assert_rows(
            [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            (0, 320),
        );
        // 両方向の回転。320 sin30 + 240 cos30と、-320 sin30から240 cos30まで。
        let (sin, cos) = 30.0_f32.to_radians().sin_cos();
        assert_rows(
            [[cos, -sin, 0.0], [sin, cos, 0.0], [0.0, 0.0, 1.0]],
            (0, 368),
        );
        assert_rows(
            [[cos, sin, 0.0], [-sin, cos, 0.0], [0.0, 0.0, 1.0]],
            (-160, 208),
        );
        // Wが一定の変換と、画面の中でWの符号が変わらない変換。
        assert_rows(
            [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]],
            (0, 240),
        );
        // Y / (1 + Y / 480)が0から240になる。
        assert_rows(
            [[1.0, 0.0, 0.0], [0.0, 1.0, 1.0 / 480.0], [0.0, 0.0, 1.0]],
            (0, 480),
        );
    }

    #[test]
    fn 映る行が決まらなければすべての行にする() {
        for matrix in [
            [[0.0; 3]; 3],
            [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            // Y / (1 + Y / 120)は、120で無限に遠くなる。
            [[1.0, 0.0, 0.0], [0.0, 1.0, 1.0 / 120.0], [0.0, 0.0, 1.0]],
            [[f32::MAX; 3]; 3],
        ] {
            assert_eq!(visible_rows(&matrix, (320, 240)), ALL, "{matrix:?}");
        }
    }
}
