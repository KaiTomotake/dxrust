//! 回転と平行移動だけの変換。IKと物理演算で使う。

use dxrust_core::math::{QuaternionD, VectorD};

/// 回転と平行移動だけの変換。平行移動は、回転の後にする。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rigid {
    pub rotation: QuaternionD,
    pub translation: VectorD,
}

impl Rigid {
    pub const IDENTITY: Self = Self {
        rotation: QuaternionD::IDENTITY,
        translation: VectorD::new(0.0, 0.0, 0.0),
    };

    pub fn apply(&self, point: VectorD) -> VectorD {
        rotate(self.rotation, point) + self.translation
    }

    pub fn apply_inverse(&self, point: VectorD) -> VectorD {
        rotate(self.rotation.conjugate(), point - self.translation)
    }

    /// この変換の後に、`next`の変換をする。
    pub fn then(&self, next: &Self) -> Self {
        Self {
            rotation: next.rotation * self.rotation,
            translation: next.apply(self.translation),
        }
    }

    /// `base`の座標で表した変換。`base`を後に掛けると、元に戻る。
    pub fn relative_to(&self, base: &Self) -> Self {
        Self {
            rotation: base.rotation.conjugate() * self.rotation,
            translation: base.apply_inverse(self.translation),
        }
    }

    /// `next`までの間を、`rate`の割合で補間する。
    pub fn lerp(&self, next: &Self, rate: f64) -> Self {
        Self {
            rotation: slerp(self.rotation, next.rotation, rate),
            translation: self.translation + (next.translation - self.translation) * rate,
        }
    }

    pub fn is_finite(&self) -> bool {
        let QuaternionD { x, y, z, w } = self.rotation;
        is_finite(self.translation) && [x, y, z, w].iter().all(|value| value.is_finite())
    }
}

pub fn is_finite(VectorD { x, y, z }: VectorD) -> bool {
    [x, y, z].iter().all(|value| value.is_finite())
}

pub fn rotate(rotation: QuaternionD, point: VectorD) -> VectorD {
    let axis = VectorD::new(rotation.x, rotation.y, rotation.z);
    let side = axis.cross(point) * 2.0;
    point + side * rotation.w + axis.cross(side)
}

/// 長さを1にする。長さが0か、有限でなければ`None`を返す。
pub fn normalize(QuaternionD { x, y, z, w }: QuaternionD) -> Option<QuaternionD> {
    let size = (x * x + y * y + z * z + w * w).sqrt();
    size.is_normal()
        .then(|| QuaternionD::new(x / size, y / size, z / size, w / size))
}

/// 大きさが角度を表すベクトルの向きを軸とする回転。
pub fn rotation_vector(vector: VectorD) -> QuaternionD {
    let angle = vector.size();
    let (sin, cos) = (angle / 2.0).sin_cos();
    // 角度が0に近くても、割り算の結果は`0.5`に近付く。
    let scale = if angle > 0.0 { sin / angle } else { 0.5 };
    QuaternionD::new(vector.x * scale, vector.y * scale, vector.z * scale, cos)
}

/// 2つの回転の間を、近い方の向きに回って補間する。
pub fn slerp(from: QuaternionD, to: QuaternionD, rate: f64) -> QuaternionD {
    let QuaternionD { x, y, z, w } = to * from.conjugate();
    let sign = if w < 0.0 { -1.0 } else { 1.0 };
    let axis = VectorD::new(x, y, z) * sign;
    let sin = axis.size();
    if sin == 0.0 {
        return from;
    }
    let angle = 2.0 * sin.atan2(w * sign);
    let rotation = rotation_vector(axis * (angle * rate / sin)) * from;
    normalize(rotation).unwrap_or(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 補間は四元数の符号によらず近い向きに回る() {
        let turn = |angle: f64| rotation_vector(VectorD::new(0.0, angle, 0.0));
        let negate = |QuaternionD { x, y, z, w }| QuaternionD::new(-x, -y, -z, -w);
        let point = VectorD::new(0.0, 0.0, 1.0);
        // 0.5ラジアンから、逆向きに-0.7ラジアンまで。
        for to in [turn(-0.7), negate(turn(-0.7))] {
            for (rate, angle) in [(0.0, 0.5), (0.25, 0.2), (0.5, -0.1), (1.0, -0.7)] {
                let actual = rotate(slerp(turn(0.5), to, rate), point);
                let expected = rotate(turn(angle), point);
                assert!((actual - expected).size() < 1e-12, "{rate} {actual:?}");
            }
        }
    }
}
