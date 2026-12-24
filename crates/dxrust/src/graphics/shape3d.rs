//! 3D空間の点、線、三角形、直方体、球、カプセル、円柱、管、円錐の描画。

mod mesh;

use dxrust_core::{
    ColorU8,
    Error as CoreError,
    math::{Real, Vector3, VectorD},
};

use self::mesh::Mesh;
use super::{
    batch::Topology,
    polygon::{check_finite, check_position},
};
use crate::{Dx, Error};

/// 光を受ける図形の色です。DxLibの図形の関数の`DifColor`と`SpcColor`に当たります。
///
/// 光沢を付けないなら、[`ColorU8`]をそのまま渡せます。`specular`は黒になります。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceColor {
    /// 図形の色と不透明度。
    pub diffuse: ColorU8,
    /// 鏡面反射光の色。光沢の部分に足します。黒なら光沢がありません。アルファは使いません。
    pub specular: ColorU8,
}

impl From<ColorU8> for SurfaceColor {
    fn from(diffuse: ColorU8) -> Self {
        Self {
            diffuse,
            specular: ColorU8::new(0, 0, 0, 255),
        }
    }
}

/// [`Dx::draw_cube_set_3d`]で描く直方体です。DxLibの`CUBEDATA`に当たります。
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(alias = "CUBEDATA")]
pub struct CubeData<T: Real = f32> {
    /// 1つの頂点の座標。
    pub pos1: Vector3<T>,
    /// `pos1`と向かい合う頂点の座標。
    pub pos2: Vector3<T>,
    /// 色と不透明度。
    pub color: SurfaceColor,
}

/// 半径を確かめて、`f64`にする。
fn check_radius<T: Real>(name: &'static str, radius: T) -> Result<f64, CoreError> {
    check_finite(name, [radius])?;
    Ok(radius.to_f64())
}

/// 3Dの図形の描画の関数です。
///
/// 座標と大きさは、`f32`でも`f64`でも指定できます。原点から遠い座標では、`f64`にすると、位置がずれません。
/// どの関数も、カメラ、[`Dx::set_transform_to_world`]、[`Dx::set_use_z_buffer_3d`]、[`Dx::set_fog_enable`]などの
/// 3D描画の設定と、[`Dx::set_draw_blend_mode`]、[`Dx::set_draw_bright`]などの設定に従います。
/// 点と線のほかは、[`Dx::set_use_back_culling`]の設定にも従います。
///
/// 点、線、三角形のほかの図形には、線だけを描くときも、ライトが当たります。[`Dx::set_use_lighting`]を`false`にすると、
/// `color`をそのまま描きます。光沢を付けるには、`color`に[`SurfaceColor`]を渡します。
///
/// `color`のアルファは不透明度で、[`Dx::set_draw_blend_mode`]の`param`と掛け合わせます。
/// [`BlendMode::NoBlend`](crate::BlendMode::NoBlend)(既定値)では、混ぜずに、色とアルファを書き込みます。
///
/// `fill`は、塗りつぶすかです。`false`なら、頂点を結ぶ線だけを描きます。線の太さは、奥行きによらず1画素です。
/// 線の終点の画素は、終点の位置によって、描かないことがあります。画素の中心ちょうどで終わる線では、
/// GPUによって結果が変わります。
///
/// `div_num`は、曲面を分ける細かさです。大きいほど滑らかになります。軸の周りは、`div_num + 4`個に分けます。
///
/// # Errors
///
/// - 座標か半径が無限大か非数のとき: [`CoreError::InvalidArgument`]
/// - カメラから見た図形の位置が、`f32`で表せる範囲を超えるとき: [`CoreError::InvalidArgument`]。
///   [`Dx::set_vertical_fog_enable`]が有効なら、ワールド座標のY座標が範囲を超えるときも同じです。
/// - 軸の両端の間の長さを、`f64`で表せないとき: [`CoreError::InvalidArgument`]
/// - 描画を使わない設定のときと、描画の資源を作れないとき: [`Error::Graphics`]
///
/// 描画はまとめて行うため、先に呼んだ描画の失敗を返すことがあります。このときは、図形も描きません。
impl Dx {
    /// 1画素の点を描きます。`DrawPixel3D`と`DrawPixel3DD`に当たります。
    ///
    /// 点の大きさは、奥行きによらず変わりません。
    #[doc(alias = "DrawPixel3D")]
    #[doc(alias = "DrawPixel3DD")]
    pub fn draw_pixel_3d<T: Real>(
        &self,
        position: Vector3<T>,
        color: ColorU8,
    ) -> Result<(), Error> {
        self.enter();
        let position = check_position("position", position)?;
        self.draw_shape_3d("position", Topology::Points, &[position], color, &[0])
    }

    /// 太さが1画素の線を描きます。`DrawLine3D`と`DrawLine3DD`に当たります。
    #[doc(alias = "DrawLine3D")]
    #[doc(alias = "DrawLine3DD")]
    pub fn draw_line_3d<T: Real>(
        &self,
        pos1: Vector3<T>,
        pos2: Vector3<T>,
        color: ColorU8,
    ) -> Result<(), Error> {
        self.enter();
        let positions = [check_position("pos1", pos1)?, check_position("pos2", pos2)?];
        self.draw_shape_3d("pos1, pos2", Topology::Lines, &positions, color, &[0, 1])
    }

    /// 三角形を描きます。`DrawTriangle3D`と`DrawTriangle3DD`に当たります。
    ///
    /// 頂点が画面で時計回りに見える面が、表になります。
    #[doc(alias = "DrawTriangle3D")]
    #[doc(alias = "DrawTriangle3DD")]
    pub fn draw_triangle_3d<T: Real>(
        &self,
        pos1: Vector3<T>,
        pos2: Vector3<T>,
        pos3: Vector3<T>,
        color: ColorU8,
        fill: bool,
    ) -> Result<(), Error> {
        self.enter();
        let positions = [
            check_position("pos1", pos1)?,
            check_position("pos2", pos2)?,
            check_position("pos3", pos3)?,
        ];
        let indices: &[_] = if fill {
            &[0, 1, 2]
        } else {
            &[0, 1, 1, 2, 2, 0]
        };
        self.draw_shape_3d(
            "pos1, pos2, pos3",
            mesh_topology(fill),
            &positions,
            color,
            indices,
        )
    }

    /// 辺が座標軸と平行な直方体を描きます。`DrawCube3D`と`DrawCube3DD`に当たります。
    ///
    /// `pos1`と`pos2`は、向かい合う2つの頂点です。どちらの座標が大きくても、同じ図形になります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{ColorU8, Vector};
    ///
    /// dx.set_use_z_buffer_3d(true);
    /// dx.set_write_z_buffer_3d(true);
    /// let red = ColorU8::new(255, 0, 0, 255);
    /// dx.draw_cube_3d(
    ///     Vector::new(0.0, 0.0, 0.0),
    ///     Vector::new(100.0, 100.0, 100.0),
    ///     red,
    ///     true,
    /// )?;
    /// # Ok(())
    /// # }
    /// ```
    #[doc(alias = "DrawCube3D")]
    #[doc(alias = "DrawCube3DD")]
    pub fn draw_cube_3d<T: Real>(
        &self,
        pos1: Vector3<T>,
        pos2: Vector3<T>,
        color: impl Into<SurfaceColor>,
        fill: bool,
    ) -> Result<(), Error> {
        self.enter();
        let pos1 = check_position("pos1", pos1)?;
        let pos2 = check_position("pos2", pos2)?;
        self.draw_mesh("pos1, pos2", &Mesh::cube(pos1, pos2, fill), color, fill)
    }

    /// いくつもの直方体を、まとめて描きます。`DrawCubeSet3D`に当たります。
    ///
    /// [`Dx::draw_cube_3d`]で1つずつ描くのと、同じ結果になります。
    ///
    /// # Errors
    ///
    /// 1つでも座標が正しくなければ、どの直方体も描きません。ほかは、[`Dx::draw_cube_3d`]と同じです。
    #[doc(alias = "DrawCubeSet3D")]
    pub fn draw_cube_set_3d<T: Real>(
        &self,
        cubes: &[CubeData<T>],
        fill: bool,
    ) -> Result<(), Error> {
        self.enter();
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for cube in cubes {
            let pos1 = check_position("cubes", cube.pos1)?;
            let pos2 = check_position("cubes", cube.pos2)?;
            let mesh = Mesh::cube(pos1, pos2, fill);
            let start = vertices.len();
            indices.extend(mesh.indices.iter().map(|index| start + index));
            vertices.extend(
                (mesh.vertices.iter()).map(|vertex| (vertex.position, vertex.normal, cube.color)),
            );
        }
        self.polygon_painter(None)?.draw_solid_surface_3d(
            "cubes",
            mesh_topology(fill),
            vertices,
            &indices,
        )
    }

    /// 球を描きます。`DrawSphere3D`と`DrawSphere3DD`に当たります。
    ///
    /// 上下には、`div_num + 2`個に分けます。`radius`が0以下なら、何も描きません。
    #[doc(alias = "DrawSphere3D")]
    #[doc(alias = "DrawSphere3DD")]
    pub fn draw_sphere_3d<T: Real>(
        &self,
        center: Vector3<T>,
        radius: T,
        div_num: u8,
        color: impl Into<SurfaceColor>,
        fill: bool,
    ) -> Result<(), Error> {
        self.enter();
        let center = check_position("center", center)?;
        let radius = check_radius("radius", radius)?;
        let mesh = if radius > 0.0 {
            Mesh::sphere(center, radius, div_num, fill)
        } else {
            Mesh::default()
        };
        self.draw_mesh("center, radius", &mesh, color, fill)
    }

    /// カプセル(両端を半球にした円柱)を描きます。`DrawCapsule3D`と`DrawCapsule3DD`に当たります。
    ///
    /// `pos1`と`pos2`は、両端の半球の中心です。同じ座標なら、球になります。半球は、それぞれ軸の向きに
    /// `div_num + 2`個に分けます。`radius`が0以下なら、何も描きません。
    #[doc(alias = "DrawCapsule3D")]
    #[doc(alias = "DrawCapsule3DD")]
    pub fn draw_capsule_3d<T: Real>(
        &self,
        pos1: Vector3<T>,
        pos2: Vector3<T>,
        radius: T,
        div_num: u8,
        color: impl Into<SurfaceColor>,
        fill: bool,
    ) -> Result<(), Error> {
        self.enter();
        let pos1 = check_position("pos1", pos1)?;
        let pos2 = check_position("pos2", pos2)?;
        let radius = check_radius("radius", radius)?;
        let mesh = if radius > 0.0 {
            Mesh::capsule(pos1, pos2, radius, div_num, fill)?
        } else {
            Mesh::default()
        };
        self.draw_mesh("pos1, pos2, radius", &mesh, color, fill)
    }

    /// 円柱を描きます。`DrawCylinder3D`と`DrawCylinder3DD`に当たります。
    ///
    /// `pos1`と`pos2`は、両端の円の中心です。同じ座標のときと、`radius`が0以下のときは、何も描きません。
    #[doc(alias = "DrawCylinder3D")]
    #[doc(alias = "DrawCylinder3DD")]
    pub fn draw_cylinder_3d<T: Real>(
        &self,
        pos1: Vector3<T>,
        pos2: Vector3<T>,
        radius: T,
        div_num: u8,
        color: impl Into<SurfaceColor>,
        fill: bool,
    ) -> Result<(), Error> {
        self.enter();
        let pos1 = check_position("pos1", pos1)?;
        let pos2 = check_position("pos2", pos2)?;
        let radius = check_radius("radius", radius)?;
        let mesh = if radius > 0.0 {
            Mesh::cylinder(pos1, pos2, radius, div_num, fill)?
        } else {
            Mesh::default()
        };
        self.draw_mesh("pos1, pos2, radius", &mesh, color, fill)
    }

    /// 厚みのある管を描きます。`DrawTube3D`と`DrawTube3DD`に当たります。
    ///
    /// `pos1`と`pos2`は、両端の円の中心です。`radii`は、内側と外側の半径です。どちらが大きくても、
    /// 同じ図形になります。負の半径は0とみなします。`pos1`と`pos2`が同じ座標のときと、半径がどちらも
    /// 0以下のときは、何も描きません。
    #[doc(alias = "DrawTube3D")]
    #[doc(alias = "DrawTube3DD")]
    pub fn draw_tube_3d<T: Real>(
        &self,
        pos1: Vector3<T>,
        pos2: Vector3<T>,
        radii: (T, T),
        div_num: u8,
        color: impl Into<SurfaceColor>,
        fill: bool,
    ) -> Result<(), Error> {
        self.enter();
        let pos1 = check_position("pos1", pos1)?;
        let pos2 = check_position("pos2", pos2)?;
        let radius1 = check_radius("radii", radii.0)?.max(0.0);
        let radius2 = check_radius("radii", radii.1)?.max(0.0);
        let (inner, outer) = (radius1.min(radius2), radius1.max(radius2));
        let mesh = if outer > 0.0 {
            Mesh::tube(pos1, pos2, (inner, outer), div_num, fill)?
        } else {
            Mesh::default()
        };
        self.draw_mesh("pos1, pos2, radii", &mesh, color, fill)
    }

    /// 円錐を描きます。`DrawCone3D`と`DrawCone3DD`に当たります。
    ///
    /// `top`は頂点、`bottom`は底の円の中心です。同じ座標のときと、`radius`が0以下のときは、何も描きません。
    #[doc(alias = "DrawCone3D")]
    #[doc(alias = "DrawCone3DD")]
    pub fn draw_cone_3d<T: Real>(
        &self,
        top: Vector3<T>,
        bottom: Vector3<T>,
        radius: T,
        div_num: u8,
        color: impl Into<SurfaceColor>,
        fill: bool,
    ) -> Result<(), Error> {
        self.enter();
        let top = check_position("top", top)?;
        let bottom = check_position("bottom", bottom)?;
        let radius = check_radius("radius", radius)?;
        let mesh = if radius > 0.0 {
            Mesh::cone(top, bottom, radius, div_num, fill)?
        } else {
            Mesh::default()
        };
        self.draw_mesh("top, bottom, radius", &mesh, color, fill)
    }

    /// `name`は、図形の位置と大きさを決める引数の名前。
    fn draw_mesh(
        &self,
        name: &'static str,
        mesh: &Mesh,
        color: impl Into<SurfaceColor>,
        fill: bool,
    ) -> Result<(), Error> {
        let color = color.into();
        let vertices = (mesh.vertices.iter()).map(|vertex| (vertex.position, vertex.normal, color));
        self.polygon_painter(None)?.draw_solid_surface_3d(
            name,
            mesh_topology(fill),
            vertices,
            &mesh.indices,
        )
    }

    fn draw_shape_3d(
        &self,
        name: &'static str,
        topology: Topology,
        positions: &[VectorD],
        color: ColorU8,
        indices: &[usize],
    ) -> Result<(), Error> {
        let vertices = positions.iter().map(|&position| (position, color));
        self.polygon_painter(None)?
            .draw_solid_3d(name, topology, vertices, indices)
    }

    /// `positions`を2つずつ結ぶ線を描く。`positions`はワールド座標で、[`Dx::set_transform_to_world`]の行列を使わない。
    pub(crate) fn draw_world_lines_3d(
        &self,
        name: &'static str,
        positions: &[VectorD],
        color: ColorU8,
    ) -> Result<(), Error> {
        let painter = self.polygon_painter(None)?.in_world();
        let vertices = positions.iter().map(|&position| (position, color));
        let indices: Vec<_> = (0..positions.len()).collect();
        painter.draw_solid_3d(name, Topology::Lines, vertices, &indices)
    }
}

/// `Mesh`の頂点の番号から作る図形。
fn mesh_topology(fill: bool) -> Topology {
    if fill {
        Topology::Triangles
    } else {
        Topology::Lines
    }
}
