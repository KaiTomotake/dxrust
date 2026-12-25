//! 頂点を渡して描くポリゴン、線、点と、3D描画に共通の処理。

use std::rc::Rc;

use dxrust_core::{
    ColorU8,
    Error as CoreError,
    math::{MatrixD, Real, Vector, Vector3, VectorD},
};
use dxrust_model::NormalTransform;
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;

use super::{
    Graph,
    Graphics,
    GraphicsState,
    SurfaceColor,
    batch::{BufferDraw, Geometry, Topology, Vertex},
    graph::{GraphArea, GraphTexture},
    lighting::{Lighting, Surface},
    state::{DrawSetting, DrawState, Transparency, without_graph_color},
    transform::{Transform, rows_fit, to_f64, view_rows},
};
use crate::{Dx, Error, GraphicsError};

/// 頂点の並びから図形を作る方法です。DxLibの`DX_PRIMTYPE_…`に当たります。
///
/// 三角形は、画面で時計回りに見える面が表になります。カリングは[`Dx::set_use_back_culling`]で設定します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[doc(alias = "DX_PRIMTYPE")]
pub enum PrimitiveType {
    /// 1つの頂点ごとに、1画素の点を描きます。
    #[doc(alias = "DX_PRIMTYPE_POINTLIST")]
    PointList,
    /// 2つの頂点ごとに、太さが1画素の線分を描きます。
    #[doc(alias = "DX_PRIMTYPE_LINELIST")]
    LineList,
    /// すべての頂点を順に結ぶ、太さが1画素の線を描きます。
    #[doc(alias = "DX_PRIMTYPE_LINESTRIP")]
    LineStrip,
    /// 3つの頂点ごとに、三角形を描きます。
    #[doc(alias = "DX_PRIMTYPE_TRIANGLELIST")]
    TriangleList,
    /// 最初の3つの頂点で三角形を描き、その後は、1つの頂点と直前の2つの頂点で三角形を描きます。
    ///
    /// 偶数番目の三角形は、頂点の順序を入れ替え、表の向きを最初の三角形とそろえます。
    #[doc(alias = "DX_PRIMTYPE_TRIANGLESTRIP")]
    TriangleStrip,
    /// 最初の頂点と、続く2つずつの隣り合う頂点で、三角形を描きます。
    #[doc(alias = "DX_PRIMTYPE_TRIANGLEFAN")]
    TriangleFan,
}

impl PrimitiveType {
    pub(super) fn topology(self) -> Topology {
        match self {
            Self::PointList => Topology::Points,
            Self::LineList | Self::LineStrip => Topology::Lines,
            Self::TriangleList | Self::TriangleStrip | Self::TriangleFan => Topology::Triangles,
        }
    }

    /// `num`個の頂点から図形を作れるか。
    pub(super) fn accepts(self, num: usize) -> bool {
        num == 0
            || match self {
                Self::PointList => true,
                Self::LineList => num.is_multiple_of(2),
                Self::LineStrip => num >= 2,
                Self::TriangleList => num.is_multiple_of(3),
                Self::TriangleStrip | Self::TriangleFan => num >= 3,
            }
    }

    /// `num`個の頂点を、[`PrimitiveType::topology`]の図形ごとに並べ直した順序。
    pub(super) fn order(self, num: usize) -> Vec<usize> {
        match self {
            Self::PointList | Self::LineList | Self::TriangleList => (0..num).collect(),
            Self::LineStrip => (1..num).flat_map(|i| [i - 1, i]).collect(),
            Self::TriangleStrip => (2..num)
                .flat_map(|i| {
                    if i.is_multiple_of(2) {
                        [i - 2, i - 1, i]
                    } else {
                        [i - 2, i, i - 1]
                    }
                })
                .collect(),
            Self::TriangleFan => (2..num).flat_map(|i| [0, i - 1, i]).collect(),
        }
    }
}

/// [`Dx::draw_polygon`]と[`Dx::draw_primitive`]の頂点です。DxLibの`VERTEX`に当たります。
///
/// Z値は、[`Dx::set_draw_z`]の値になります。
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(alias = "VERTEX")]
pub struct PolygonVertex {
    /// 画面の座標。
    pub position: (f32, f32),
    /// 画像の座標。左上が(0.0, 0.0)、右下が(1.0, 1.0)です。
    pub uv: (f32, f32),
    /// 画像に掛ける色。画像がなければ、そのままの色になります。アルファは不透明度です。
    pub diffuse: ColorU8,
}

/// 奥行きを持つ、2D描画の頂点です。DxLibの`VERTEX2D`に当たります。
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(alias = "VERTEX2D")]
pub struct Vertex2d {
    /// 画面の座標とZ値。Z値は、手前が0、奥が1で、[`Dx::set_draw_z`]の値の代わりに使います。
    pub position: Vector,
    /// 視点からの奥行きの逆数。
    ///
    /// 奥行きの違う頂点の間では、画像と色を、遠近に合わせて補間します。画面の位置は変わりません。
    /// 遠近を考えないなら、すべて1.0にします。
    pub rhw: f32,
    /// テクスチャの座標。左上が(0.0, 0.0)、右下が(1.0, 1.0)です。
    pub uv: (f32, f32),
    /// 画像に掛ける色。画像がなければ、そのままの色になります。アルファは不透明度です。
    pub diffuse: ColorU8,
}

/// 3D描画の頂点です。DxLibの`VERTEX3D`と`VERTEX_3D`に当たります。
///
/// 原点から遠い座標では、`T`を[`f64`]にすると、位置がずれません。
///
/// ライトの計算をするかと、使う色は、[`Dx::set_use_lighting`]などで設定します。
/// 計算をしなければ、`normal`と`specular`は結果に影響しません。
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(alias = "VERTEX3D")]
#[doc(alias = "VERTEX_3D")]
pub struct Vertex3d<T: Real = f32> {
    /// 座標。[`Dx::set_transform_to_world`]の行列で変換します。
    pub position: Vector3<T>,
    /// 法線。面から垂直に離れる向きです。長さは結果に影響しません。
    ///
    /// 面を回転したり拡大したりする[`Dx::set_transform_to_world`]の行列では、面に垂直な向きのまま変わります。
    /// 長さが0なら、どの向きから照らしても、光が真横から当たるときと同じ明るさになります。
    pub normal: Vector3<T>,
    /// テクスチャの座標。左上が(0.0, 0.0)、右下が(1.0, 1.0)です。
    pub uv: (f32, f32),
    /// 画像に掛ける色。画像がなければ、そのままの色になります。アルファは不透明度です。
    pub diffuse: ColorU8,
    /// 鏡面反射光の色。光沢の部分に足します。黒なら光沢がありません。アルファは使いません。
    pub specular: ColorU8,
}

/// `values`がすべて有限の値かを確かめる。
pub(crate) fn check_finite<T: Real>(
    name: &'static str,
    values: impl IntoIterator<Item = T>,
) -> Result<(), CoreError> {
    if values.into_iter().all(|value| value.is_finite()) {
        Ok(())
    } else {
        Err(CoreError::invalid_argument(name, "有限の値にしてください"))
    }
}

/// `position`の成分がすべて有限の値かを確かめて、`f64`にする。
pub(crate) fn check_position<T: Real>(
    name: &'static str,
    position: Vector3<T>,
) -> Result<VectorD, CoreError> {
    check_finite(name, [position.x, position.y, position.z])?;
    Ok(to_f64(position))
}

/// 頂点を、図形ごとに並べ直した順序。
struct Order {
    topology: Topology,
    indices: Vec<usize>,
}

impl Order {
    /// 頂点を順に使う。
    fn new(primitive_type: PrimitiveType, vertex_num: usize) -> Result<Self, CoreError> {
        if !primitive_type.accepts(vertex_num) {
            return Err(CoreError::invalid_argument(
                "vertices",
                "図形を作れる数にしてください",
            ));
        }
        Ok(Self {
            topology: primitive_type.topology(),
            indices: primitive_type.order(vertex_num),
        })
    }

    /// `indices`の番号の頂点を使う。
    fn indexed<I: Copy + TryInto<usize>>(
        primitive_type: PrimitiveType,
        vertex_num: usize,
        indices: &[I],
    ) -> Result<Self, CoreError> {
        if !primitive_type.accepts(indices.len()) {
            return Err(CoreError::invalid_argument(
                "indices",
                "図形を作れる数にしてください",
            ));
        }
        let indices = indices
            .iter()
            .map(|&index| index.try_into().ok().filter(|&index| index < vertex_num))
            .collect::<Option<Vec<_>>>()
            .ok_or(CoreError::invalid_argument(
                "indices",
                "頂点の数より小さい、0以上の番号にしてください",
            ))?;
        Ok(Self {
            topology: primitive_type.topology(),
            indices: primitive_type
                .order(indices.len())
                .into_iter()
                .map(|i| indices[i])
                .collect(),
        })
    }
}

/// ワールド行列で変換する前の、3D描画の頂点。
#[derive(Debug, Clone, Copy)]
pub(super) struct LocalVertex {
    pub(super) position: VectorD,
    /// 長さは問わない。
    pub(super) normal: VectorD,
    pub(super) uv: [f32; 2],
    pub(super) diffuse: ColorU8,
    pub(super) specular: ColorU8,
}

impl LocalVertex {
    /// ライトの影響を受けない描画の頂点。
    pub(super) fn without_light(position: VectorD, uv: [f32; 2], diffuse: ColorU8) -> Self {
        Self {
            position,
            normal: VectorD::new(0.0, 0.0, 0.0),
            uv,
            diffuse,
            specular: ColorU8::default(),
        }
    }
}

/// ポリゴンや3Dの図形を描くために集めたもの。
pub(super) struct Painter<'a> {
    state: &'a GraphicsState,
    graphics: Rc<Graphics>,
    pub(super) setting: DrawSetting,
    /// 描く画像と、その中で使う範囲。画像を使わないなら`None`。
    texture: Option<(&'a GraphTexture, GraphArea)>,
    /// 頂点の座標がワールド座標か。`false`なら、[`Dx::set_transform_to_world`]の行列で変換する。
    in_world: bool,
}

impl Painter<'_> {
    /// 頂点の座標を、ワールド座標とみなす。
    pub(super) fn in_world(self) -> Self {
        Self {
            in_world: true,
            ..self
        }
    }

    /// 頂点の色。
    fn vertex_color(&self, color: ColorU8) -> ColorU8 {
        match self.texture {
            Some(_) => self.setting.vertex_color(color),
            None => self.setting.shape_color(color),
        }
    }

    /// 画像の範囲の左、上、右、下の、テクスチャの座標。
    pub(super) fn area_uv(&self) -> [f32; 4] {
        let Some((texture, area)) = &self.texture else {
            return [0.0, 0.0, 1.0, 1.0];
        };
        let (width, height) = (texture.width as f32, texture.height as f32);
        [
            area.x / width,
            area.y / height,
            (area.x + area.width) / width,
            (area.y + area.height) / height,
        ]
    }

    /// カメラの右と上の向き。ワールド座標で表す。
    pub(super) fn billboard_axes(&self) -> (VectorD, VectorD) {
        let matrix = self
            .state
            .transform(|transform| transform.camera.billboard_matrix());
        let axis = |row: usize| VectorD::new(matrix.m[row][0], matrix.m[row][1], matrix.m[row][2]);
        (axis(0), axis(1))
    }

    /// 画像を描く状態。画像を使わなければ、アルファを持つ白い画像とみなす。
    pub(super) fn graph_state(&self, topology: Topology, trans: bool) -> DrawState {
        let transparency = match &self.texture {
            Some((texture, _)) => texture.transparency,
            None => Some(Transparency::AlphaChannel),
        };
        let state = self
            .setting
            .graph_state(transparency.filter(|_| trans), false);
        let mut state = match self.texture {
            Some(_) => state.with_texture_address(&self.setting),
            // 白い画像のどこを読んでも同じ色になるように、範囲の外の扱いは既定のままにする。
            None => without_graph_color(state),
        };
        state.topology = topology;
        state
    }

    /// 頂点をそのまま使って描く。
    fn draw(&self, state: &DrawState, vertices: &[Vertex]) -> Result<(), Error> {
        Ok(self
            .graphics
            .draw_vertices(state, &self.texture_view()?, vertices)?)
    }

    fn texture_view(&self) -> Result<ID3D11ShaderResourceView, GraphicsError> {
        Ok(match self.texture {
            Some((texture, _)) => texture.gpu()?.view.clone(),
            None => self.graphics.batch.white().clone(),
        })
    }

    /// 2D描画の頂点を、`order`の順に描く。
    fn draw_2d(&self, state: DrawState, vertices: &[Vertex], order: &Order) -> Result<(), Error> {
        let vertices: Vec<_> = order.indices.iter().map(|&i| vertices[i]).collect();
        self.draw(&state.with_culling(&self.setting), &vertices)
    }

    /// 現在の設定での、面の色の決め方。原典の`VERTEX3D`を使う描画に当たる。
    fn surface(&self) -> Surface {
        let material = self.state.lights.material.get();
        // シャドウマップには深度だけを描くので、ライトの計算はいらない。
        let lighting = if self.graphics.draws_shadow_map() {
            None
        } else {
            material.lighting_mode(
                self.graphics.device.feature_level,
                self.graphics.uses_shadow_map(),
            )
        };
        let specular = if lighting.is_none() {
            None
        } else if !material.use_specular {
            Some([0.0; 3])
        } else if !material.use_vertex_specular {
            let [r, g, b, _] = (self.setting).material_color(material.param.specular, false);
            Some([r, g, b])
        } else {
            None
        };
        let shape = self.texture.is_none();
        Surface {
            diffuse: (!material.use_vertex_diffuse)
                .then(|| (self.setting).material_color(material.param.diffuse, shape)),
            specular,
            lighting,
        }
    }

    /// 3D描画の頂点を、ライトとマテリアルの設定を使わずに、`indices`の順に描く。`state`は、2D描画の状態。
    ///
    /// `f32`で表せる範囲を超える頂点があれば、何も描かずに、`name`の引数の`Error`を返す。
    pub(super) fn draw_3d(
        &self,
        name: &'static str,
        state: DrawState,
        vertices: impl IntoIterator<Item = LocalVertex>,
        indices: &[usize],
    ) -> Result<(), Error> {
        self.draw_surface_3d(name, state, Surface::default(), vertices, indices)
    }

    /// 3D描画の頂点を、`indices`の順に描く。`state`は、2D描画の状態。
    ///
    /// `f32`で表せる範囲を超える頂点があれば、何も描かずに、`name`の引数の`Error`を返す。
    fn draw_surface_3d(
        &self,
        name: &'static str,
        state: DrawState,
        surface: Surface,
        vertices: impl IntoIterator<Item = LocalVertex>,
        indices: &[usize],
    ) -> Result<(), Error> {
        let use_height = self.setting.depth_fog.uses_height();
        let (state, vertices, lighting) = self.state.transform(|transform| {
            let world = if self.in_world {
                &MatrixD::IDENTITY
            } else {
                &transform.world
            };
            let light = surface.lighting.map(|_| {
                (
                    NormalTransform::new(world, &transform.camera.view),
                    self.lighting(transform),
                )
            });
            // 原点から遠くてもずれないように、ビュー座標までは`f64`で計算する。
            let vertices: Option<Vec<_>> = vertices
                .into_iter()
                .map(|vertex| {
                    let world_pos = vertex.position.transform(world);
                    let view_pos = world_pos.transform(&transform.camera.view);
                    // 高さは、高さによるフォグだけに使う。
                    let world_y = if use_height { world_pos.y } else { 0.0 };
                    [view_pos.x, view_pos.y, view_pos.z, world_y]
                        .iter()
                        .all(|&value| (value as f32).is_finite())
                        .then(|| {
                            let drawn =
                                Vertex::new_3d(view_pos, world_y, vertex.uv, vertex.diffuse);
                            match &light {
                                Some((normal, _)) => {
                                    drawn.with_light(normal.apply(vertex.normal), vertex.specular)
                                }
                                None => drawn,
                            }
                        })
                })
                .collect();
            let state = state.into_3d(&self.setting, transform, surface);
            (state, vertices, light.map(|(_, lighting)| lighting))
        });
        let vertices = vertices.ok_or(CoreError::invalid_argument(
            name,
            "カメラから見た位置か、フォグに使う高さが、f32で表せる範囲を超えています",
        ))?;
        let vertices: Vec<_> = indices.iter().map(|&i| vertices[i]).collect();
        if let Some(lighting) = &lighting {
            self.graphics.set_lighting(lighting)?;
        }
        self.draw(&state, &vertices)
    }

    /// ライトの計算に使う値。
    fn lighting(&self, transform: &Transform) -> Lighting {
        Lighting {
            constants: (self.state.lights).constants(transform, self.setting.bright()),
            shadow: self.graphics.shadow(&transform.camera.inverse_view),
        }
    }

    /// 頂点バッファの図形を、3D描画で描く。原典の`VERTEX3D`を使う描画に当たる。
    ///
    /// `extent`は、頂点の座標の絶対値の上限。変換後の位置が`f32`で表せないほど遠くなりうるなら、`Error`を返す。
    pub(super) fn draw_buffer_3d(
        &self,
        geometry: &Geometry,
        extent: f32,
        trans: bool,
    ) -> Result<(), Error> {
        let surface = self.surface();
        let use_height = self.setting.depth_fog.uses_height();
        let (state, rows, normals, lighting) = self.state.transform(|transform| {
            let state = self
                .graph_state(geometry.topology, trans)
                .with_culling(&self.setting)
                .into_3d(&self.setting, transform, surface);
            let (world, view) = (&transform.world, &transform.camera.view);
            let rows = view_rows(world, view, use_height);
            let normals = NormalTransform::new(world, view).to_f32();
            let lighting = surface.lighting.map(|_| self.lighting(transform));
            (state, rows, normals, lighting)
        });
        if !rows_fit(&rows, extent) {
            return Err(CoreError::invalid_argument(
                "vertex_buffer",
                "カメラから見た位置か、フォグに使う高さが、f32で表せる範囲を超えることがあります",
            )
            .into());
        }
        // 機能レベル9.1の命令の数の上限を超えないように、マテリアルの色を使うかの切り替えも、ここでまとめる。
        let (diffuse_scale, diffuse_offset) = match surface.diffuse {
            Some(color) => ([0.0; 4], color),
            None => (self.setting).vertex_color_factors(self.texture.is_none()),
        };
        let (specular_scale, specular_offset) = match surface.specular {
            Some(color) => ([0.0; 3], color),
            None => (self.setting.bright(), [0.0; 3]),
        };
        let with_zero = |[r, g, b]: [f32; 3]| [r, g, b, 0.0];
        let [row_x, row_y, row_z, origin] = rows.map(|row| row.map(|value| value as f32));
        let [normal_x, normal_y, normal_z] = normals;
        let constants = [
            row_x,
            row_y,
            row_z,
            origin,
            normal_x,
            normal_y,
            normal_z,
            diffuse_scale,
            diffuse_offset,
            with_zero(specular_scale),
            with_zero(specular_offset),
        ];
        if let Some(lighting) = &lighting {
            self.graphics.set_lighting(lighting)?;
        }
        let texture = self.texture_view()?;
        Ok(self.graphics.draw_buffer(
            &state,
            &texture,
            &BufferDraw {
                geometry,
                constants: &constants,
                bones: None,
                maps: None,
                second_target: None,
            },
            None,
        )?)
    }

    /// 単色の3Dの点、線、三角形を、ライトとマテリアルの設定を使わずに描く。
    pub(super) fn draw_solid_3d(
        &self,
        name: &'static str,
        topology: Topology,
        vertices: impl IntoIterator<Item = (VectorD, ColorU8)>,
        indices: &[usize],
    ) -> Result<(), Error> {
        self.draw_3d(
            name,
            self.setting
                .solid_state(topology)
                .with_culling(&self.setting),
            vertices.into_iter().map(|(position, color)| {
                LocalVertex::without_light(position, [0.0; 2], self.setting.shape_color(color))
            }),
            indices,
        )
    }

    /// 単色の3Dの立体を描く。`vertices`は、位置、法線、色の順。
    pub(super) fn draw_solid_surface_3d(
        &self,
        name: &'static str,
        topology: Topology,
        vertices: impl IntoIterator<Item = (VectorD, VectorD, SurfaceColor)>,
        indices: &[usize],
    ) -> Result<(), Error> {
        self.draw_surface_3d(
            name,
            self.setting
                .solid_state(topology)
                .with_culling(&self.setting),
            self.surface(),
            vertices
                .into_iter()
                .map(|(position, normal, color)| LocalVertex {
                    position,
                    normal,
                    uv: [0.0; 2],
                    diffuse: self.setting.shape_color(color.diffuse),
                    specular: self.setting.vertex_color(color.specular),
                }),
            indices,
        )
    }
}

/// 2D描画の頂点に使える座標と`rhw`かを確かめて、視点からの奥行きを返す。
pub(super) fn check_position_2d(position: Vector, rhw: f32) -> Result<f32, CoreError> {
    let Vector { x, y, z } = position;
    check_finite("vertices", [x, y, z])?;
    if !(0.0..=1.0).contains(&z) {
        return Err(CoreError::invalid_argument(
            "vertices",
            "Z値は0から1までの値にしてください",
        ));
    }
    let w = rhw.recip();
    // 非正規化数は、GPUでは0になる。
    if !(rhw > 0.0 && rhw.is_normal() && w.is_normal()) {
        return Err(CoreError::invalid_argument(
            "vertices",
            "rhwは、逆数も表せる正の値にしてください",
        ));
    }
    Ok(w)
}

/// `Painter::draw_2d`に渡す頂点にする。
fn vertices_2d(painter: &Painter<'_>, vertices: &[Vertex2d]) -> Result<Vec<Vertex>, CoreError> {
    vertices
        .iter()
        .map(|vertex| {
            let Vector { x, y, z } = vertex.position;
            let (u, v) = vertex.uv;
            let w = check_position_2d(vertex.position, vertex.rhw)?;
            check_finite("vertices", [u, v])?;
            let color = painter.vertex_color(vertex.diffuse);
            Ok(Vertex::new_2d_with_z([x, y, z], w, [u, v], color))
        })
        .collect()
}

impl Dx {
    /// `graph`が`None`なら、画像を使わない。
    pub(super) fn polygon_painter<'a>(
        &'a self,
        graph: Option<&'a Graph>,
    ) -> Result<Painter<'a>, Error> {
        let inner = self.enter();
        let texture = match graph {
            Some(graph) => {
                let resource = graph.get(inner)?;
                Some((&*resource.texture, resource.area))
            }
            None => None,
        };
        let graphics = inner.graphics.get()?;
        if let Some((texture, _)) = texture {
            texture.check_drawable(&graphics)?;
        }
        Ok(Painter {
            state: &inner.graphics,
            graphics,
            setting: inner.graphics.draw_setting.get(),
            texture,
            in_world: false,
        })
    }

    fn draw_ordered_2d(
        &self,
        vertices: &[Vertex2d],
        order: &Order,
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        let painter = self.polygon_painter(graph)?;
        let vertices = vertices_2d(&painter, vertices)?;
        let mut state = painter.graph_state(order.topology, trans);
        state.z = None;
        painter.draw_2d(state, &vertices, order)
    }

    fn draw_ordered_3d<T: Real>(
        &self,
        vertices: &[Vertex3d<T>],
        order: &Order,
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        let painter = self.polygon_painter(graph)?;
        let vertices = vertices
            .iter()
            .map(|vertex| {
                let (u, v) = vertex.uv;
                check_finite("vertices", [u, v])?;
                Ok(LocalVertex {
                    position: check_position("vertices", vertex.position)?,
                    normal: check_position("vertices", vertex.normal)?,
                    uv: [u, v],
                    diffuse: painter.vertex_color(vertex.diffuse),
                    specular: painter.setting.vertex_color(vertex.specular),
                })
            })
            .collect::<Result<Vec<_>, CoreError>>()?;
        let state = painter
            .graph_state(order.topology, trans)
            .with_culling(&painter.setting);
        painter.draw_surface_3d(
            "vertices",
            state,
            painter.surface(),
            vertices,
            &order.indices,
        )
    }
}

/// 頂点を渡して描く、ポリゴン、線、点の描画の関数です。
///
/// 名前に`polygon`が付く関数は、3つの頂点ごとに三角形を描きます。`primitive`が付く関数は、[`PrimitiveType`]で
/// 図形の種類を選びます。`indexed`が付く関数は、使う頂点を番号で指定します。番号は`u16`や`u32`などの整数です。
/// 頂点か番号が空なら、何も描きません。
///
/// `graph`は、図形に貼る画像です。`None`なら、画像を使わず、頂点の色で描きます。
/// `trans`は、画像と頂点のアルファの扱いで、[`Dx::draw_graph`]と同じです。画像を使わないときは、
/// アルファを持つ白い画像を貼るときと同じように、頂点のアルファを不透明度として使います。
///
/// 画像の座標は、[`Dx::draw_polygon`]と[`Dx::draw_primitive`]の`uv_scaling`が`true`のときを除き、
/// テクスチャの全体を0.0から1.0とします。分割した画像でも、分割する前の画像の全体が基準です。
/// 使っている範囲は、[`Dx::graph_use_base_graph_area`]で得られます。
/// 0.0から1.0の範囲の外は、[`Dx::set_texture_address_mode`]の設定に従います。
///
/// どの関数も、[`Dx::set_draw_blend_mode`]、[`Dx::set_draw_bright`]、[`Dx::set_use_back_culling`]などの設定に従います。
/// 頂点の色とアルファに、輝度と`set_draw_blend_mode`の`param`を掛けます。
/// 2D描画の関数は[`Dx::set_transform_to_2d`]、名前が`_3d`で終わる関数は、カメラ、[`Dx::set_transform_to_world`]、
/// [`Dx::set_fog_enable`]などの3D描画の設定も使います。
/// 名前が`_3d`で終わる関数では、ライトが当たり、頂点の法線の向きによって明るさが変わります。
/// 頂点の色をそのまま描くには、[`Dx::set_use_lighting`]を`false`にします。
///
/// 線の終点の画素は、終点の位置によって、描かないことがあります。画素の中心ちょうどで終わる線では、
/// GPUによって結果が変わります。
///
/// # Errors
///
/// - 頂点か番号の数が、図形を作れる数でないとき: [`CoreError::InvalidArgument`]。三角形なら3の倍数、
///   [`PrimitiveType::LineList`]なら2の倍数、続けて描く種類なら、1つ目の図形を作れる数以上が必要です。
/// - 番号が、負の値か、頂点の数以上のとき: [`CoreError::InvalidArgument`]
/// - 頂点の座標、法線、画像の座標が、無限大か非数のとき: [`CoreError::InvalidArgument`]
/// - 3D描画で、カメラから見た頂点の位置が、`f32`で表せる範囲を超えるとき: [`CoreError::InvalidArgument`]。
///   [`Dx::set_vertical_fog_enable`]が有効なら、ワールド座標のY座標が範囲を超えるときも同じです。
/// - ほかは、[`Dx::draw_graph`]と同じです。
impl Dx {
    /// 三角形を描きます。`DrawPolygon`に当たります。
    ///
    /// `uv_scaling`を`true`にすると、画像の座標の0.0から1.0が、分割した画像の範囲に当たります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, graph: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::{ColorU8, PolygonVertex};
    ///
    /// let vertex = |position, uv| PolygonVertex {
    ///     position,
    ///     uv,
    ///     diffuse: ColorU8::new(255, 255, 255, 255),
    /// };
    /// let vertices = [
    ///     vertex((100.0, 100.0), (0.0, 0.0)),
    ///     vertex((200.0, 100.0), (1.0, 0.0)),
    ///     vertex((100.0, 200.0), (0.0, 1.0)),
    /// ];
    /// dx.draw_polygon(&vertices, Some(graph), true, true)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn draw_polygon(
        &self,
        vertices: &[PolygonVertex],
        graph: Option<&Graph>,
        trans: bool,
        uv_scaling: bool,
    ) -> Result<(), Error> {
        self.draw_primitive(
            vertices,
            PrimitiveType::TriangleList,
            graph,
            trans,
            uv_scaling,
        )
    }

    /// 種類を選んで、図形を描きます。`DrawPolygonBase`に当たります。
    ///
    /// `uv_scaling`は、[`Dx::draw_polygon`]と同じです。
    #[doc(alias = "DrawPolygonBase")]
    pub fn draw_primitive(
        &self,
        vertices: &[PolygonVertex],
        primitive_type: PrimitiveType,
        graph: Option<&Graph>,
        trans: bool,
        uv_scaling: bool,
    ) -> Result<(), Error> {
        self.enter();
        let order = Order::new(primitive_type, vertices.len())?;
        let painter = self.polygon_painter(graph)?;
        let [left, top, right, bottom] = if uv_scaling {
            painter.area_uv()
        } else {
            [0.0, 0.0, 1.0, 1.0]
        };
        let vertices = vertices
            .iter()
            .map(|vertex| {
                let ((x, y), (u, v)) = (vertex.position, vertex.uv);
                check_finite("vertices", [x, y, u, v])?;
                let uv = [u * (right - left) + left, v * (bottom - top) + top];
                Ok(Vertex::new(
                    [x, y],
                    uv,
                    painter.vertex_color(vertex.diffuse),
                ))
            })
            .collect::<Result<Vec<_>, CoreError>>()?;
        let state = painter.graph_state(order.topology, trans);
        painter.draw_2d(state, &vertices, &order)
    }

    /// Z値と遠近を指定して、三角形を描きます。`DrawPolygon2D`に当たります。
    ///
    /// # Errors
    ///
    /// 頂点のZ値が0から1の範囲の外のときと、`rhw`が正の値でないか、逆数を表せないほど大きいか小さいときも、
    /// [`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "DrawPolygon2D")]
    pub fn draw_polygon_2d(
        &self,
        vertices: &[Vertex2d],
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        self.draw_primitive_2d(vertices, PrimitiveType::TriangleList, graph, trans)
    }

    /// 頂点を番号で指定して、三角形を描きます。
    /// `DrawPolygonIndexed2D`と`DrawPolygon32bitIndexed2D`に当たります。
    ///
    /// # Errors
    ///
    /// 番号の数は3の倍数にします。ほかは、[`Dx::draw_polygon_2d`]と同じです。
    #[doc(alias = "DrawPolygonIndexed2D")]
    #[doc(alias = "DrawPolygon32bitIndexed2D")]
    pub fn draw_polygon_indexed_2d<I: Copy + TryInto<usize>>(
        &self,
        vertices: &[Vertex2d],
        indices: &[I],
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        self.draw_primitive_indexed_2d(vertices, indices, PrimitiveType::TriangleList, graph, trans)
    }

    /// 種類、Z値、遠近を指定して、図形を描きます。`DrawPrimitive2D`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_polygon_2d`]と同じです。
    #[doc(alias = "DrawPrimitive2D")]
    pub fn draw_primitive_2d(
        &self,
        vertices: &[Vertex2d],
        primitive_type: PrimitiveType,
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        self.enter();
        let order = Order::new(primitive_type, vertices.len())?;
        self.draw_ordered_2d(vertices, &order, graph, trans)
    }

    /// 頂点を番号で指定して、図形を描きます。
    /// `DrawPrimitiveIndexed2D`と`DrawPrimitive32bitIndexed2D`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::draw_polygon_2d`]と同じです。
    #[doc(alias = "DrawPrimitiveIndexed2D")]
    #[doc(alias = "DrawPrimitive32bitIndexed2D")]
    pub fn draw_primitive_indexed_2d<I: Copy + TryInto<usize>>(
        &self,
        vertices: &[Vertex2d],
        indices: &[I],
        primitive_type: PrimitiveType,
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        self.enter();
        let order = Order::indexed(primitive_type, vertices.len(), indices)?;
        self.draw_ordered_2d(vertices, &order, graph, trans)
    }

    /// 3D空間の三角形を描きます。`DrawPolygon3D`と`DrawPolygon3D2`に当たります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, graph: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::{ColorU8, Vector, Vertex3d};
    ///
    /// let vertex = |x, y, u, v| Vertex3d {
    ///     position: Vector::new(x, y, 0.0),
    ///     normal: Vector::new(0.0, 0.0, -1.0),
    ///     uv: (u, v),
    ///     diffuse: ColorU8::new(255, 255, 255, 255),
    ///     specular: ColorU8::new(0, 0, 0, 255),
    /// };
    /// let vertices = [
    ///     vertex(0.0, 100.0, 0.0, 0.0),
    ///     vertex(100.0, 100.0, 1.0, 0.0),
    ///     vertex(0.0, 0.0, 0.0, 1.0),
    ///     vertex(100.0, 0.0, 1.0, 1.0),
    /// ];
    /// // 4つの頂点を使い回して、四角形を描く。
    /// dx.draw_polygon_indexed_3d(&vertices, &[0, 1, 2, 3, 2, 1], Some(graph), false)?;
    /// # Ok(())
    /// # }
    /// ```
    #[doc(alias = "DrawPolygon3D")]
    #[doc(alias = "DrawPolygon3D2")]
    pub fn draw_polygon_3d<T: Real>(
        &self,
        vertices: &[Vertex3d<T>],
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        self.draw_primitive_3d(vertices, PrimitiveType::TriangleList, graph, trans)
    }

    /// 頂点を番号で指定して、3D空間の三角形を描きます。
    /// `DrawPolygonIndexed3D`と`DrawPolygon32bitIndexed3D`に当たります。
    #[doc(alias = "DrawPolygonIndexed3D")]
    #[doc(alias = "DrawPolygon32bitIndexed3D")]
    pub fn draw_polygon_indexed_3d<T: Real, I: Copy + TryInto<usize>>(
        &self,
        vertices: &[Vertex3d<T>],
        indices: &[I],
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        self.draw_primitive_indexed_3d(vertices, indices, PrimitiveType::TriangleList, graph, trans)
    }

    /// 種類を選んで、3D空間の図形を描きます。`DrawPrimitive3D`と`DrawPolygon3DBase`に当たります。
    #[doc(alias = "DrawPrimitive3D")]
    #[doc(alias = "DrawPolygon3DBase")]
    pub fn draw_primitive_3d<T: Real>(
        &self,
        vertices: &[Vertex3d<T>],
        primitive_type: PrimitiveType,
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        self.enter();
        let order = Order::new(primitive_type, vertices.len())?;
        self.draw_ordered_3d(vertices, &order, graph, trans)
    }

    /// 頂点を番号で指定して、3D空間の図形を描きます。
    /// `DrawPrimitiveIndexed3D`、`DrawPrimitive32bitIndexed3D`、`DrawPolygonIndexed3DBase`、
    /// `DrawPolygon32bitIndexed3DBase`に当たります。
    #[doc(alias = "DrawPrimitiveIndexed3D")]
    #[doc(alias = "DrawPrimitive32bitIndexed3D")]
    #[doc(alias = "DrawPolygonIndexed3DBase")]
    #[doc(alias = "DrawPolygon32bitIndexed3DBase")]
    pub fn draw_primitive_indexed_3d<T: Real, I: Copy + TryInto<usize>>(
        &self,
        vertices: &[Vertex3d<T>],
        indices: &[I],
        primitive_type: PrimitiveType,
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        self.enter();
        let order = Order::indexed(primitive_type, vertices.len(), indices)?;
        self.draw_ordered_3d(vertices, &order, graph, trans)
    }
}
