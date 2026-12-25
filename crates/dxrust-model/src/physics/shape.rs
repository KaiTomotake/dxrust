//! 剛体の形。

use dxrust_core::math::{Vector, VectorD};

use super::math::Basis;
use crate::RigidBodyShape;

/// 最も大きい慣性モーメントに対する、ほかの軸の慣性モーメントの割合の下限。
///
/// 円柱の部分の長さが半径の76倍ほどのカプセルの割合に当たる。これより細い形だけに影響する。
const MIN_INERTIA_RATIO: f64 = 1e-3;

/// 剛体の形。中心が原点にある。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// Y軸に沿う線分から`radius`までの範囲。球では、`half_height`が0になる。
    Round { radius: f64, half_height: f64 },
    /// 中心から面までの長さ。
    Box { half: [f64; 3] },
}

impl Shape {
    /// 負の大きさと、有限でない大きさは0にする。
    pub fn new(shape: RigidBodyShape, size: Vector) -> Self {
        let [width, height, depth] = [size.x, size.y, size.z].map(|size| {
            let size = f64::from(size);
            if size.is_finite() { size.max(0.0) } else { 0.0 }
        });
        match shape {
            RigidBodyShape::Sphere => Self::Round {
                radius: width,
                half_height: 0.0,
            },
            RigidBodyShape::Box => Self::Box {
                half: [width, height, depth],
            },
            RigidBodyShape::Capsule => Self::Round {
                radius: width,
                half_height: height / 2.0,
            },
        }
    }

    /// 質量が1のときの、各軸の慣性モーメント。
    ///
    /// 太さのない形では、長さの方向の軸だけが0になり、どんな力でも無限に速く回る。[`MIN_INERTIA_RATIO`]で下限を決める。
    pub fn inertia(&self) -> [f64; 3] {
        let inertia = self.exact_inertia();
        let min = inertia.into_iter().fold(0.0, f64::max) * MIN_INERTIA_RATIO;
        inertia.map(|value| value.max(min))
    }

    fn exact_inertia(&self) -> [f64; 3] {
        match *self {
            Self::Round {
                radius,
                half_height,
            } => {
                let square = radius * radius;
                let height = half_height * 2.0;
                // 円柱と、両端を合わせた球の体積の比は、高さと、半径の3分の4倍の比になる。
                let cylinder = height / (height + radius * 4.0 / 3.0);
                let cylinder = if cylinder.is_finite() { cylinder } else { 0.0 };
                let sphere = 1.0 - cylinder;
                let side = cylinder * (square / 4.0 + height * height / 12.0)
                    + sphere * (square * 0.4 + height * height / 4.0 + height * radius * 3.0 / 8.0);
                [side, square * (cylinder / 2.0 + sphere * 0.4), side]
            }
            Self::Box { half } => {
                let [x, y, z] = half.map(|half| half * half / 3.0);
                [y + z, z + x, x + y]
            }
        }
    }

    /// 各軸に平行な、形を囲む箱の、中心から面までの長さ。
    pub fn extent(&self, basis: &Basis) -> VectorD {
        match *self {
            Self::Round {
                radius,
                half_height,
            } => {
                let VectorD { x, y, z } = basis.0[1];
                let size = |axis: f64| axis.abs() * half_height + radius;
                VectorD::new(size(x), size(y), size(z))
            }
            Self::Box { half } => {
                let [x, y, z] = std::array::from_fn(|axis| {
                    let VectorD { x, y, z } = basis.0[axis] * half[axis];
                    VectorD::new(x.abs(), y.abs(), z.abs())
                });
                x + y + z
            }
        }
    }

    /// 最も薄い向きの、中心から表面までの長さ。
    pub fn thickness(&self) -> f64 {
        match *self {
            Self::Round { radius, .. } => radius,
            Self::Box { half: [x, y, z] } => x.min(y).min(z),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_2;

    use super::*;
    use crate::rigid::rotation_vector;

    fn shape(shape: RigidBodyShape, x: f32, y: f32, z: f32) -> Shape {
        Shape::new(shape, Vector::new(x, y, z))
    }

    #[test]
    fn 形を囲む箱と厚みは寸法から決まる() {
        // Z軸の周りに90度回すと、X軸とY軸が入れ替わる。
        let turned = Basis::new(rotation_vector(VectorD::new(0.0, 0.0, FRAC_PI_2)));
        let cases = [
            (RigidBodyShape::Sphere, [3.0, 3.0, 3.0], 3.0),
            (RigidBodyShape::Capsule, [3.0, 3.5, 3.0], 3.0),
            (RigidBodyShape::Box, [3.0, 1.0, 2.0], 1.0),
        ];
        for (kind, [x, y, z], thickness) in cases {
            let shape = shape(kind, 3.0, 1.0, 2.0);
            assert_eq!(shape.thickness(), thickness, "{kind:?}");
            for (basis, expected) in [
                (
                    Basis::new(rotation_vector(VectorD::default())),
                    VectorD::new(x, y, z),
                ),
                (turned, VectorD::new(y, x, z)),
            ] {
                let difference = shape.extent(&basis) - expected;
                assert!(difference.size() < 1e-12, "{kind:?} {difference:?}");
            }
        }
        assert_eq!(shape(RigidBodyShape::Box, 1.0, 3.0, 2.0).thickness(), 1.0);
        assert_eq!(shape(RigidBodyShape::Box, 2.0, 3.0, 1.0).thickness(), 1.0);
    }

    #[test]
    fn 負の大きさと有限でない大きさは0になる() {
        for value in [-1.0, f32::NAN, f32::INFINITY] {
            for kind in [
                RigidBodyShape::Sphere,
                RigidBodyShape::Box,
                RigidBodyShape::Capsule,
            ] {
                let expected = shape(kind, 0.0, 0.0, 0.0);
                assert_eq!(shape(kind, value, value, value), expected);
            }
        }
    }
}
