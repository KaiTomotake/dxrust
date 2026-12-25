//! 参照用メッシュの三角形との当たり判定。
//!
//! 三角形を囲む直方体の木を作り、調べる図形の近くにある三角形だけを、`dxrust_core::geometry`で判定する。
//! 木は、判定が要らない三角形を除くためだけに使う。すべての三角形を判定したときと、結果は変わらない。

use std::ops::Range;

use dxrust_core::{
    geometry::{
        Capsule,
        Cube,
        Segment,
        Sphere,
        Triangle,
        hit_check_capsule_triangle,
        hit_check_line_cube,
        hit_check_line_triangle,
        hit_check_sphere_triangle,
        hit_check_triangle_triangle,
        segment_triangle_analyse,
        triangle_barycenter,
        triangle_point_analyse,
    },
    math::{Vector, VectorD},
};

use crate::{ModelError, RefPolygon, ReferenceMesh};

/// 木の末端の1つにまとめる、三角形の数の上限。
const LEAF_POLYGON_NUM: usize = 4;

/// 当たり判定で当たった三角形です。DxLibの`MV1_COLL_RESULT_POLY`のうち、三角形を表す部分です。
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(alias = "MV1_COLL_RESULT_POLY")]
pub struct ModelCollPoly {
    /// 三角形が属するフレームの番号。
    pub frame: usize,
    /// 三角形が属するメッシュの、モデル全体での番号。
    pub mesh: usize,
    /// 判定した範囲での、三角形の番号。同じ範囲の参照用メッシュの、[`ReferenceMesh::polygons`]の番号と同じです。
    pub polygon: usize,
    /// 三角形の材質の番号。
    pub material: usize,
    /// 3つの頂点の座標。
    pub positions: [Vector; 3],
    /// 面の法線。長さは1です。頂点が時計回りに見える側を向きます。
    pub normal: Vector,
    /// 3つの頂点それぞれに、最も強く影響するフレームの番号。
    pub max_weight_frames: [usize; 3],
}

/// 当たり判定で当たった三角形と、その上の座標です。DxLibの`MV1_COLL_RESULT_POLY`に当たります。
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(alias = "MV1_COLL_RESULT_POLY")]
pub struct ModelCollHit {
    /// 当たった座標。
    pub position: Vector,
    /// `position`の、三角形の各頂点の重み。0から1の値で、合計は1です。
    ///
    /// [`ModelCollPoly::positions`]に重みを掛けて足すと、`position`になります。
    pub weights: [f32; 3],
    /// 当たった三角形。
    pub poly: ModelCollPoly,
}

/// 座標軸に平行な直方体。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bounds {
    min: [f32; 3],
    max: [f32; 3],
}

impl Bounds {
    /// 何も含まない直方体。
    const EMPTY: Self = Self {
        min: [f32::INFINITY; 3],
        max: [f32::NEG_INFINITY; 3],
    };

    fn new(positions: &[Vector]) -> Self {
        positions.iter().fold(Self::EMPTY, |bounds, position| {
            let point = [position.x, position.y, position.z];
            bounds.union(&Self {
                min: point,
                max: point,
            })
        })
    }

    /// 有限でない座標がある三角形は、どの図形にも当たらないので、何も含まない直方体にする。
    fn of_polygon(mesh: &ReferenceMesh, polygon: &RefPolygon) -> Self {
        let positions = mesh.polygon_positions(polygon);
        let is_finite = |v: &Vector| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        if positions.iter().all(is_finite) {
            Self::new(&positions)
        } else {
            Self::EMPTY
        }
    }

    fn union(&self, other: &Self) -> Self {
        Self {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        }
    }

    fn is_empty(&self) -> bool {
        self.min[0] > self.max[0]
    }

    /// `f64`にした、最小値と最大値。
    fn corners(&self) -> [VectorD; 2] {
        [self.min, self.max].map(|[x, y, z]| VectorD::new(x.into(), y.into(), z.into()))
    }

    /// 座標の絶対値の最大値。
    fn largest(&self) -> f64 {
        let values = self.min.iter().chain(&self.max);
        values.fold(0.0, |largest, value| largest.max(f64::from(value.abs())))
    }
}

/// 調べる図形を囲む形。線分から`radius`以内の範囲で表す。
struct Query {
    segment: Segment<f64>,
    radius: f64,
    /// 図形の座標と半径の絶対値の最大値。
    largest: f64,
}

/// `geometry`の判定が接しているとみなす隙間より、確実に大きい隙間。`largest`は、座標と半径の絶対値の最大値。
///
/// `geometry`は、`EPSILON`の4倍に`largest`を掛けた隙間まで許す。
fn margin(largest: f64) -> f64 {
    8.0 * f64::from(f32::EPSILON) * largest
}

impl Query {
    fn new(segment: Segment, radius: f32) -> Self {
        let bounds = Bounds::new(&[segment.start, segment.end]);
        let radius = f64::from(radius);
        Self {
            segment: Segment::new(segment.start.into(), segment.end.into()),
            radius,
            largest: bounds.largest().max(radius),
        }
    }

    /// 直方体の中にある三角形に当たる可能性があるか。
    fn is_near(&self, bounds: &Bounds) -> bool {
        let margin = self.radius + margin(self.largest.max(bounds.largest()));
        let margin = VectorD::new(margin, margin, margin);
        let [min, max] = bounds.corners();
        hit_check_line_cube(self.segment, Cube::new(min - margin, max + margin)).is_some()
    }
}

/// 木の節。子孫は直後に続く。
#[derive(Debug, Clone)]
struct Node {
    bounds: Bounds,
    /// この節の三角形の、`Collision::order`での範囲。
    polygons: Range<usize>,
    /// 2つ目の子の番号。1つ目の子は、この節の直後にある。末端なら`None`。
    second: Option<usize>,
    /// 最後の子孫の次の番号。
    end: usize,
}

/// 参照用メッシュの三角形との当たり判定をするための情報です。
///
/// 座標が有限でない三角形と、つぶれていて面の向きが決まらない三角形には、どの図形も当たりません。
#[derive(Debug, Clone)]
pub struct Collision {
    mesh: ReferenceMesh,
    /// 三角形の番号を、近いものが続くように並べ替えたもの。
    order: Vec<usize>,
    nodes: Vec<Node>,
}

impl Collision {
    /// `mesh`の三角形と判定するための情報を作ります。
    ///
    /// # Errors
    ///
    /// メモリが足りないとき: [`ModelError::OutOfMemory`]
    pub fn new(mesh: ReferenceMesh) -> Result<Self, ModelError> {
        let num = mesh.polygons().len();
        let mut bounds = Vec::new();
        let mut order = Vec::new();
        let mut nodes = Vec::new();
        bounds
            .try_reserve_exact(num)
            .and_then(|()| order.try_reserve_exact(num))
            // 末端には2つ以上の三角形が入るので、節の数は三角形の数より少ない。三角形が1つのときだけ、同じ数になる。
            .and_then(|()| nodes.try_reserve_exact(num))
            .map_err(|_| ModelError::OutOfMemory)?;
        let polygons = mesh.polygons().iter();
        bounds.extend(polygons.map(|polygon| Bounds::of_polygon(&mesh, polygon)));
        order.extend(0..num);
        if num > 0 {
            build(&mut nodes, &mut order, &bounds, 0..num);
        }
        Ok(Self { mesh, order, nodes })
    }

    /// 頂点の座標だけが違う`mesh`に置き換えます。
    ///
    /// [`Self::new`]で作り直すより速く、結果は同じです。頂点が大きく動くと、作り直したときより判定が遅くなることがあります。
    ///
    /// # Errors
    ///
    /// 三角形の数が違うとき: [`ModelError::InvalidSource`]。`self`は変わりません。
    pub fn refresh(&mut self, mesh: ReferenceMesh) -> Result<(), ModelError> {
        if mesh.polygons().len() != self.order.len() {
            let reason = "三角形の数が違います";
            return Err(ModelError::InvalidSource { reason });
        }
        self.mesh = mesh;
        // 子は親より後ろにあるので、後ろから求める。
        for index in (0..self.nodes.len()).rev() {
            let node = &self.nodes[index];
            let bounds = match node.second {
                Some(second) => (self.nodes[index + 1].bounds).union(&self.nodes[second].bounds),
                None => (self.order[node.polygons.clone()].iter())
                    .map(|&polygon| self.polygon_bounds(polygon))
                    .fold(Bounds::EMPTY, |a, b| a.union(&b)),
            };
            self.nodes[index].bounds = bounds;
        }
        Ok(())
    }

    /// 判定に使う、三角形と頂点を返します。
    pub fn mesh(&self) -> &ReferenceMesh {
        &self.mesh
    }

    /// 三角形をまとめた直方体の、最小の座標と最大の座標を返します。
    pub fn boxes(&self) -> impl Iterator<Item = [VectorD; 2]> {
        (self.nodes.iter())
            .filter(|node| node.second.is_none() && !node.bounds.is_empty())
            .map(|node| node.bounds.corners())
    }

    fn polygon_bounds(&self, polygon: usize) -> Bounds {
        Bounds::of_polygon(&self.mesh, &self.mesh.polygons()[polygon])
    }

    /// 囲む直方体が`is_near`を満たす三角形のうち、つぶれていないものを、番号の順に返す。
    fn search(&self, is_near: impl Fn(&Bounds) -> bool) -> impl Iterator<Item = ModelCollPoly> {
        let is_near = |bounds: &Bounds| !bounds.is_empty() && is_near(bounds);
        let mut found = Vec::new();
        let mut index = 0;
        while let Some(node) = self.nodes.get(index) {
            if !is_near(&node.bounds) {
                index = node.end;
                continue;
            }
            // 節の子孫は直後に続くので、2つ目の子は、1つ目の子の子孫の次に調べることになる。
            index += 1;
            if node.second.is_none() {
                let polygons = self.order[node.polygons.clone()].iter().copied();
                found.extend(polygons.filter(|&polygon| is_near(&self.polygon_bounds(polygon))));
            }
        }
        found.sort_unstable();
        found.into_iter().filter_map(|polygon| self.poly(polygon))
    }

    /// `index`番目の三角形の情報。つぶれていて、面の向きが決まらなければ`None`。
    fn poly(&self, index: usize) -> Option<ModelCollPoly> {
        let polygon = &self.mesh.polygons()[index];
        let positions = self.mesh.polygon_positions(polygon);
        // 一直線に並ぶ頂点を動かすと、丸めの誤差で、意味のない向きが求まることがある。`geometry`と同じ基準で除く。
        triangle_barycenter(Triangle { positions }, positions[0])?;
        let [a, b, c] = positions.map(VectorD::from);
        let normal = (b - a).cross(c - a).normalize()?;
        Some(ModelCollPoly {
            frame: polygon.frame,
            mesh: polygon.mesh,
            polygon: index,
            material: polygon.material,
            positions,
            normal: Vector::new(normal.x as f32, normal.y as f32, normal.z as f32),
            max_weight_frames: polygon
                .vertices
                .map(|vertex| self.mesh.vertices()[vertex].max_weight_frame),
        })
    }

    /// 線分が当たる三角形を、すべて返します。三角形の番号の順に並びます。
    ///
    /// 座標は、線分の始点から見て、その三角形に最初に当たる位置です。
    pub fn check_line(&self, line: Segment) -> Vec<ModelCollHit> {
        let query = Query::new(line, 0.0);
        self.search(|bounds| query.is_near(bounds))
            .filter_map(|poly| {
                let position = hit_check_line_triangle(line, poly.triangle())?;
                Some(poly.hit_at(position))
            })
            .collect()
    }

    /// 線分が当たる三角形のうち、始点から見て最初に当たるものを返します。
    ///
    /// 同じ距離の三角形が複数あれば、番号が最も小さいものです。
    pub fn check_line_nearest(&self, line: Segment) -> Option<ModelCollHit> {
        let start = VectorD::from(line.start);
        let distance = |hit: &ModelCollHit| (VectorD::from(hit.position) - start).square_size();
        self.check_line(line)
            .into_iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
    }

    /// 球が当たる三角形を、すべて返します。三角形の番号の順に並びます。
    ///
    /// 座標は、三角形の上の、球の中心に最も近い点です。
    pub fn check_sphere(&self, sphere: Sphere) -> Vec<ModelCollHit> {
        let query = Query::new(Segment::new(sphere.center, sphere.center), sphere.radius);
        self.search(|bounds| query.is_near(bounds))
            .filter(|poly| hit_check_sphere_triangle(sphere, poly.triangle()))
            .map(|poly| poly.hit_at(sphere.center))
            .collect()
    }

    /// カプセルが当たる三角形を、すべて返します。三角形の番号の順に並びます。
    ///
    /// 座標は、三角形の上の、カプセルの中心の線分に最も近い点です。複数あれば、線分の始点に近いものです。
    pub fn check_capsule(&self, capsule: Capsule) -> Vec<ModelCollHit> {
        let query = Query::new(capsule.segment, capsule.radius);
        self.search(|bounds| query.is_near(bounds))
            .filter(|poly| hit_check_capsule_triangle(capsule, poly.triangle()))
            .map(|poly| {
                let nearest = segment_triangle_analyse(capsule.segment, poly.triangle()).triangle;
                ModelCollHit {
                    position: nearest.position,
                    weights: nearest.weights,
                    poly,
                }
            })
            .collect()
    }

    /// 三角形`triangle`が当たる三角形を、すべて返します。三角形の番号の順に並びます。
    pub fn check_triangle(&self, triangle: Triangle) -> Vec<ModelCollPoly> {
        let bounds = Bounds::new(&triangle.positions);
        let is_near = |other: &Bounds| {
            let margin = margin(bounds.largest().max(other.largest()));
            let is_apart = |a: f32, b: f32| f64::from(a) - f64::from(b) > margin;
            !(0..3).any(|i| {
                is_apart(bounds.min[i], other.max[i]) || is_apart(other.min[i], bounds.max[i])
            })
        };
        self.search(is_near)
            .filter(|poly| hit_check_triangle_triangle(triangle, poly.triangle()))
            .collect()
    }
}

impl ModelCollPoly {
    fn triangle(&self) -> Triangle {
        Triangle {
            positions: self.positions,
        }
    }

    /// 三角形の上の、`position`に最も近い点に当たったことにする。
    fn hit_at(self, position: Vector) -> ModelCollHit {
        let nearest = triangle_point_analyse(self.triangle(), position).triangle;
        ModelCollHit {
            position: nearest.position,
            weights: nearest.weights,
            poly: self,
        }
    }
}

/// `polygons`の範囲の節を、子孫と一緒に`nodes`に加える。半分に分けていくので、再帰の深さは範囲の長さの対数になる。
fn build(nodes: &mut Vec<Node>, order: &mut [usize], bounds: &[Bounds], polygons: Range<usize>) {
    let index = nodes.len();
    let part = &mut order[polygons.clone()];
    nodes.push(Node {
        bounds: (part.iter()).fold(Bounds::EMPTY, |a, &polygon| a.union(&bounds[polygon])),
        polygons: polygons.clone(),
        second: None,
        end: index + 1,
    });
    if part.len() <= LEAF_POLYGON_NUM {
        return;
    }
    // 中心が最も広がっている軸で、同じ数に分ける。
    let center = |polygon: usize, axis: usize| {
        let Bounds { min, max } = &bounds[polygon];
        f64::from(min[axis]) + f64::from(max[axis])
    };
    let spread = |axis: usize| {
        let (min, max) = (part.iter())
            .map(|&polygon| center(polygon, axis))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), value| {
                (min.min(value), max.max(value))
            });
        max - min
    };
    let spreads = [0, 1, 2].map(spread);
    let axis = [1, 2].into_iter().fold(0, |axis, other| {
        if spreads[other] > spreads[axis] {
            other
        } else {
            axis
        }
    });
    let half = part.len() / 2;
    part.select_nth_unstable_by(half, |&a, &b| center(a, axis).total_cmp(&center(b, axis)));
    let middle = polygons.start + half;
    build(nodes, order, bounds, polygons.start..middle);
    nodes[index].second = Some(nodes.len());
    build(nodes, order, bounds, middle..polygons.end);
    nodes[index].end = nodes.len();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 節の終わりは最後の子孫の次を指す() {
        for num in [1, 4, 5, 9, 100] {
            let bounds: Vec<_> = (0..num)
                .map(|index| Bounds::new(&[Vector::new(index as f32, 0.0, 0.0)]))
                .collect();
            let mut nodes = Vec::new();
            build(&mut nodes, &mut Vec::from_iter(0..num), &bounds, 0..num);
            assert_eq!(nodes[0].end, nodes.len());
            for (index, node) in nodes.iter().enumerate() {
                match node.second {
                    None => assert_eq!(node.end, index + 1),
                    Some(second) => {
                        assert_eq!(nodes[index + 1].end, second);
                        assert_eq!(nodes[second].end, node.end);
                    }
                }
            }
        }
    }
}
