//! 法線の変換。

use dxrust_core::math::{MatrixD, VectorD};

/// 法線を、頂点と一緒に変換するものです。
///
/// 拡大率が軸ごとに違っても面に垂直になるように、行列の余因子を使います。反転する行列でも、外側を向いたままになります。
pub struct NormalTransform([VectorD; 3]);

impl NormalTransform {
    /// `world`、`view`の順に掛ける変換を作ります。平行移動の成分は使いません。
    pub fn new(world: &MatrixD, view: &MatrixD) -> Self {
        // 大きな値の積があふれないように、先に大きさをそろえる。
        let world = scaled_rows(rows(world));
        let [x, y, z] = scaled_rows(rows(view));
        let view = MatrixD::from_axes(x, y, z, VectorD::new(0.0, 0.0, 0.0));
        let [x, y, z] = world.map(|row| row.transform_sr(&view));
        let cofactors = [y.cross(z), z.cross(x), x.cross(y)];
        let sign = if x.dot(cofactors[0]) < 0.0 { -1.0 } else { 1.0 };
        Self(cofactors.map(|row| row * sign))
    }

    /// シェーダーに渡す行を返します。法線のX、Y、Zに順に掛けて足すと、変換後の向きになります。長さは1になりません。
    pub fn to_f32(&self) -> [[f32; 4]; 3] {
        scaled_rows(self.0).map(|VectorD { x, y, z }| [x, y, z, 0.0].map(|value| value as f32))
    }

    /// 長さを1にした、変換後の法線を返します。向きが決まらなければ、長さが0になります。
    pub fn apply(&self, normal: VectorD) -> VectorD {
        let zero = VectorD::new(0.0, 0.0, 0.0);
        let Some(VectorD { x, y, z }) = normal.normalize() else {
            return zero;
        };
        let [row_x, row_y, row_z] = self.0;
        (row_x * x + row_y * y + row_z * z)
            .normalize()
            .unwrap_or(zero)
    }
}

/// 行列の、拡大と回転の成分の行。
fn rows(matrix: &MatrixD) -> [VectorD; 3] {
    [0, 1, 2].map(|i| VectorD::new(matrix.m[i][0], matrix.m[i][1], matrix.m[i][2]))
}

/// 絶対値が最大の成分を1にする。すべて0なら、そのまま返す。
fn scaled_rows(rows: [VectorD; 3]) -> [VectorD; 3] {
    let largest = rows
        .iter()
        .flat_map(|row| [row.x, row.y, row.z])
        .fold(0.0_f64, |largest, value| largest.max(value.abs()));
    if largest == 0.0 {
        return rows;
    }
    rows.map(|VectorD { x, y, z }| VectorD::new(x / largest, y / largest, z / largest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> VectorD {
        VectorD::new(x, y, z)
    }

    #[track_caller]
    fn assert_near(actual: VectorD, expected: VectorD) {
        assert!(
            (actual - expected).size() < 1e-12,
            "{actual:?} {expected:?}"
        );
    }

    const IDENTITY: MatrixD = MatrixD::IDENTITY;

    #[test]
    fn 法線は変換後の面に垂直で外側を向く() {
        let rotation = MatrixD::rotation_x(0.7) * MatrixD::rotation_y(-1.9);
        let (u, w) = (v(1.0, 2.0, -0.5), v(-0.3, 0.4, 2.0));
        let normal = u.cross(w);
        for scale in [
            v(1.0, 1.0, 1.0),
            v(3.0, 0.2, 5.0),
            // 反転する行列。
            v(-1.0, 1.0, 1.0),
            v(-2.0, -3.0, -0.5),
        ] {
            let world = MatrixD::scaling(scale) * rotation;
            let view = MatrixD::rotation_z(0.4) * MatrixD::translation(v(10.0, 20.0, 30.0));
            let actual = NormalTransform::new(&world, &view).apply(normal);
            let to_view = |value: VectorD| value.transform_sr(&world).transform_sr(&view);
            assert!((actual.size() - 1.0).abs() < 1e-12, "{scale:?}");
            assert!(actual.dot(to_view(u)).abs() < 1e-12, "{scale:?}");
            assert!(actual.dot(to_view(w)).abs() < 1e-12, "{scale:?}");
            // 元の法線の側にある点は、変換後も法線の側にある。
            assert!(actual.dot(to_view(normal)) > 0.0, "{scale:?}");
        }
    }

    #[test]
    fn 極端な行列でも法線の向きが決まる() {
        let normal = v(0.0, 3.0, 4.0);
        for scale in [1e-150, 1e-20, 1e20, 1e200] {
            let world = MatrixD::scaling(v(scale, scale, scale));
            let actual = NormalTransform::new(&world, &IDENTITY).apply(normal);
            assert_near(actual, v(0.0, 0.6, 0.8));
            let actual = NormalTransform::new(&IDENTITY, &world).apply(normal * scale);
            assert_near(actual, v(0.0, 0.6, 0.8));
        }
        // 厚さが0になる行列では、つぶれた面に垂直になる。
        let flat = MatrixD::scaling(v(1.0, 1.0, 0.0));
        let actual = NormalTransform::new(&flat, &IDENTITY).apply(normal);
        assert_near(actual, v(0.0, 0.0, 1.0));
        // 向きが決まらなければ、長さが0になる。
        let zero = v(0.0, 0.0, 0.0);
        let point = MatrixD::scaling(zero);
        assert_eq!(NormalTransform::new(&point, &IDENTITY).apply(normal), zero);
        assert_eq!(NormalTransform::new(&IDENTITY, &IDENTITY).apply(zero), zero);
    }

    /// シェーダーは、渡された行を使って、`apply`と同じ向きを求める。
    #[test]
    fn シェーダーに渡す法線の行は極端な行列でも桁があふれない() {
        let normal = v(0.0, 0.6, 0.8);
        for scale in [
            v(1.0, 1.0, 1.0),
            v(3.0, 0.2, -5.0),
            v(1.0, 1e-30, 1e-30),
            v(1e200, 1e200, 1e200),
        ] {
            let world = MatrixD::scaling(scale) * MatrixD::rotation_x(0.4);
            let transform = NormalTransform::new(&world, &MatrixD::rotation_y(0.7));
            let rows = transform.to_f32();
            let largest = (rows.as_flattened().iter()).fold(0.0_f32, |a, b| a.max(b.abs()));
            assert_eq!(largest, 1.0, "{scale:?}");
            let sum =
                |i: usize| f64::from(rows[1][i]) * normal.y + f64::from(rows[2][i]) * normal.z;
            let actual = v(sum(0), sum(1), sum(2)).normalize().unwrap();
            let difference = (actual - transform.apply(normal)).size();
            assert!(difference < 1e-6, "{scale:?} {difference}");
        }
    }
}
