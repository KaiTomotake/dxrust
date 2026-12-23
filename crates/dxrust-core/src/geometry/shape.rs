use crate::math::{Real, Vector3, VectorD};

/// 2点を結ぶ線分です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Segment<T = f32> {
    /// 始点。
    pub start: Vector3<T>,
    /// 終点。
    pub end: Vector3<T>,
}

impl<T> Segment<T> {
    /// 始点と終点から線分を作ります。
    pub const fn new(start: Vector3<T>, end: Vector3<T>) -> Self {
        Self { start, end }
    }
}

/// 三角形です。面には表と裏の区別がありません。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Triangle<T = f32> {
    /// 3つの頂点。
    pub positions: [Vector3<T>; 3],
}

impl<T> Triangle<T> {
    /// 3つの頂点から三角形を作ります。
    pub const fn new(position1: Vector3<T>, position2: Vector3<T>, position3: Vector3<T>) -> Self {
        Self {
            positions: [position1, position2, position3],
        }
    }
}

/// 無限に広がる平面です。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane<T = f32> {
    position: Vector3<T>,
    normal: Vector3<T>,
}

impl<T: Real> Plane<T> {
    /// 平面上の1点と法線から平面を作ります。法線の長さは1でなくても構いません。
    ///
    /// 法線の長さが0のときと、無限大かNaNの成分があるときは`None`です。
    pub fn new(position: Vector3<T>, normal: Vector3<T>) -> Option<Self> {
        normal.normalize()?;
        Some(Self { position, normal })
    }

    /// 平面上の1点を返します。
    pub const fn position(self) -> Vector3<T> {
        self.position
    }

    /// 法線を、作成時に渡した長さのまま返します。
    pub const fn normal(self) -> Vector3<T> {
        self.normal
    }
}

/// 球です。内側も含みます。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sphere<T = f32> {
    /// 中心の座標。
    pub center: Vector3<T>,
    /// 半径。
    pub radius: T,
}

impl<T> Sphere<T> {
    /// 中心と半径から球を作ります。
    pub const fn new(center: Vector3<T>, radius: T) -> Self {
        Self { center, radius }
    }
}

/// カプセルです。線分からの距離が半径以下の点の集まりで、内側も含みます。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Capsule<T = f32> {
    /// 両端の半球の中心を結ぶ線分。
    pub segment: Segment<T>,
    /// 半径。
    pub radius: T,
}

impl<T> Capsule<T> {
    /// 両端の半球の中心と、半径からカプセルを作ります。
    pub const fn new(start: Vector3<T>, end: Vector3<T>, radius: T) -> Self {
        Self {
            segment: Segment::new(start, end),
            radius,
        }
    }
}

/// 各辺が座標軸に平行な直方体です。内側も含みます。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cube<T = f32> {
    /// 1つの頂点。
    pub position1: Vector3<T>,
    /// `position1`の対角にある頂点。
    pub position2: Vector3<T>,
}

impl<T> Cube<T> {
    /// 対角にある2つの頂点から直方体を作ります。成分の大小の順序は問いません。
    pub const fn new(position1: Vector3<T>, position2: Vector3<T>) -> Self {
        Self {
            position1,
            position2,
        }
    }
}

/// 円錐です。内側も含みます。
///
/// 頂点と底面の中心が同じ円錐は、底面の向きが決まらないため、どの点にも当たりません。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cone<T = f32> {
    /// 頂点の座標。
    pub top: Vector3<T>,
    /// 底面の中心の座標。
    pub bottom: Vector3<T>,
    /// 底面の半径。
    pub radius: T,
}

impl<T> Cone<T> {
    /// 頂点、底面の中心、底面の半径から円錐を作ります。
    pub const fn new(top: Vector3<T>, bottom: Vector3<T>, radius: T) -> Self {
        Self {
            top,
            bottom,
            radius,
        }
    }
}

/// `f64`の図形に変換する。`f32`の値は、誤差なく変換できる。
pub(super) trait Widen {
    type Output;

    fn widen(self) -> Self::Output;
}

impl<T: Real> Widen for Vector3<T> {
    type Output = VectorD;

    fn widen(self) -> VectorD {
        VectorD::new(self.x.to_f64(), self.y.to_f64(), self.z.to_f64())
    }
}

impl<T: Real> Widen for Segment<T> {
    type Output = Segment<f64>;

    fn widen(self) -> Segment<f64> {
        Segment::new(self.start.widen(), self.end.widen())
    }
}

impl<T: Real> Widen for Triangle<T> {
    type Output = Triangle<f64>;

    fn widen(self) -> Triangle<f64> {
        Triangle {
            positions: self.positions.map(Widen::widen),
        }
    }
}

pub(super) fn narrow<T: Real>(value: VectorD) -> Vector3<T> {
    Vector3::new(
        T::from_f64(value.x),
        T::from_f64(value.y),
        T::from_f64(value.z),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::test_util::{test_both, vector};

    test_both! {
        fn 平面は渡した値を保つ<T>() {
            let plane = Plane::<T>::new(vector(1.0, 2.0, 3.0), vector(0.0, -4.0, 3.0)).unwrap();
            assert_eq!(plane.position(), vector(1.0, 2.0, 3.0));
            assert_eq!(plane.normal(), vector(0.0, -4.0, 3.0));
        }

        fn 向きの決まらない法線では平面を作れない<T>() {
            for normal in [
                vector::<T>(0.0, 0.0, 0.0),
                vector(f64::INFINITY, 0.0, 0.0),
                vector(0.0, f64::NAN, 1.0),
            ] {
                assert_eq!(Plane::new(vector(0.0, 0.0, 0.0), normal), None, "{normal:?}");
            }
        }
    }
}
