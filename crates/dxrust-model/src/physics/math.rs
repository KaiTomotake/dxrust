//! 物理演算で使う、3行3列の行列。

use dxrust_core::math::{QuaternionD, VectorD};

/// 回転した後の、X軸、Y軸、Z軸の向き。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Basis(pub [VectorD; 3]);

impl Basis {
    /// `rotation`は、長さが1であること。
    pub fn new(QuaternionD { x, y, z, w }: QuaternionD) -> Self {
        Self([
            VectorD::new(
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y + z * w),
                2.0 * (z * x - y * w),
            ),
            VectorD::new(
                2.0 * (x * y - z * w),
                1.0 - 2.0 * (z * z + x * x),
                2.0 * (y * z + x * w),
            ),
            VectorD::new(
                2.0 * (z * x + y * w),
                2.0 * (y * z - x * w),
                1.0 - 2.0 * (x * x + y * y),
            ),
        ])
    }

    /// 回転する前の座標を、回転した後の座標に変える。
    pub fn apply(&self, [x, y, z]: [f64; 3]) -> VectorD {
        self.0[0] * x + self.0[1] * y + self.0[2] * z
    }

    /// 回転した後の座標を、回転する前の座標に変える。
    pub fn apply_inverse(&self, vector: VectorD) -> [f64; 3] {
        self.0.map(|axis| axis.dot(vector))
    }

    /// 回転する前の軸ごとに`scale`を掛ける、対称な行列。
    pub fn scaled(&self, scale: [f64; 3]) -> Symmetric {
        let mut rows = [VectorD::new(0.0, 0.0, 0.0); 3];
        for (axis, scale) in self.0.iter().zip(scale) {
            let scaled = *axis * scale;
            for (row, value) in rows.iter_mut().zip([axis.x, axis.y, axis.z]) {
                *row += scaled * value;
            }
        }
        Symmetric(rows)
    }
}

/// 対称な行列。行を並べる。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Symmetric([VectorD; 3]);

impl Symmetric {
    pub const ZERO: Self = Self([VectorD::new(0.0, 0.0, 0.0); 3]);

    pub fn apply(&self, vector: VectorD) -> VectorD {
        let [x, y, z] = self.0.map(|row| row.dot(vector));
        VectorD::new(x, y, z)
    }
}

/// `normal`に垂直で、互いに垂直な、長さが1の2つのベクトル。`normal`の長さは1であること。
pub fn tangents(normal: VectorD) -> [VectorD; 2] {
    let base = if normal.x.abs() < 0.6 {
        VectorD::new(1.0, 0.0, 0.0)
    } else {
        VectorD::new(0.0, 1.0, 0.0)
    };
    let first = normal.cross(base);
    let first = first * (1.0 / first.size());
    [first, normal.cross(first)]
}
