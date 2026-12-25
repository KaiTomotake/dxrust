use std::{
    array::from_fn,
    ops::{Add, Mul},
};

use super::{Real, Vector3};

/// 4行4列の行列です。
///
/// 行ベクトルを左から掛ける規約で、`m[行][列]`の順に並びます。平行移動の成分は`m[3][0..3]`です。
/// 要素の並びとメモリ上の配置は、DxLibの`MATRIX`と同じです。
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct Matrix4<T> {
    /// 行列の要素。`m[行][列]`です。
    pub m: [[T; 4]; 4],
}

/// `f32`の行列です。DxLibの`MATRIX`に当たります。
pub type Matrix = Matrix4<f32>;
/// `f64`の行列です。DxLibの`MATRIX_D`に当たります。
pub type MatrixD = Matrix4<f64>;

impl<T> Matrix4<T> {
    /// 行を並べた配列から行列を作ります。
    pub const fn new(m: [[T; 4]; 4]) -> Self {
        Self { m }
    }
}

impl<T: Real> Matrix4<T> {
    /// 単位行列です。
    #[doc(alias = "CreateIdentityMatrix")]
    #[doc(alias = "MGetIdent")]
    pub const IDENTITY: Self = Self::diagonal(T::ONE, T::ONE, T::ONE);

    const fn diagonal(x: T, y: T, z: T) -> Self {
        let o = T::ZERO;
        Self::new([[x, o, o, o], [o, y, o, o], [o, o, z, o], [o, o, o, T::ONE]])
    }

    /// 軸ごとの倍率で拡大する行列を作ります。
    #[doc(alias = "CreateScalingMatrix")]
    #[doc(alias = "MGetScale")]
    pub const fn scaling(scale: Vector3<T>) -> Self {
        Self::diagonal(scale.x, scale.y, scale.z)
    }

    /// 平行移動する行列を作ります。
    #[doc(alias = "CreateTranslationMatrix")]
    #[doc(alias = "MGetTranslate")]
    pub const fn translation(offset: Vector3<T>) -> Self {
        let mut result = Self::IDENTITY;
        result.m[3] = [offset.x, offset.y, offset.z, T::ONE];
        result
    }

    /// X軸を中心に回転する行列を作ります。正の角度は、Y軸からZ軸への向きです。
    #[doc(alias = "CreateRotationXMatrix")]
    #[doc(alias = "MGetRotX")]
    pub fn rotation_x(angle: T) -> Self {
        let (sin, cos) = angle.sin_cos();
        let mut result = Self::IDENTITY;
        result.m[1][1] = cos;
        result.m[1][2] = sin;
        result.m[2][1] = -sin;
        result.m[2][2] = cos;
        result
    }

    /// Y軸を中心に回転する行列を作ります。正の角度は、Z軸からX軸への向きです。
    #[doc(alias = "CreateRotationYMatrix")]
    #[doc(alias = "MGetRotY")]
    pub fn rotation_y(angle: T) -> Self {
        let (sin, cos) = angle.sin_cos();
        let mut result = Self::IDENTITY;
        result.m[0][0] = cos;
        result.m[0][2] = -sin;
        result.m[2][0] = sin;
        result.m[2][2] = cos;
        result
    }

    /// Z軸を中心に回転する行列を作ります。正の角度は、X軸からY軸への向きです。
    #[doc(alias = "CreateRotationZMatrix")]
    #[doc(alias = "MGetRotZ")]
    pub fn rotation_z(angle: T) -> Self {
        let (sin, cos) = angle.sin_cos();
        let mut result = Self::IDENTITY;
        result.m[0][0] = cos;
        result.m[0][1] = sin;
        result.m[1][0] = -sin;
        result.m[1][1] = cos;
        result
    }

    /// 原点を通る軸を中心に回転する行列を作ります。
    ///
    /// 軸がX軸、Y軸、Z軸の正の向きのとき、[`rotation_x`](Self::rotation_x)、
    /// [`rotation_y`](Self::rotation_y)、[`rotation_z`](Self::rotation_z)と同じ回転になります。
    /// 軸の長さは結果に影響しません。軸を正規化できないときは`None`です。
    #[doc(alias = "MGetRotAxis")]
    pub fn rotation_axis(axis: Vector3<T>, angle: T) -> Option<Self> {
        let (sin, cos) = angle.sin_cos();
        Some(Self::from_unit_axis(axis.normalize()?, sin, cos))
    }

    /// `from`の向きを`to`の向きに変える、角度が最小の回転行列を作ります。
    ///
    /// 2つの向きが正反対のときは、`from`に垂直な軸の1つを選んで半回転します。
    /// どちらかを正規化できないときは`None`です。
    #[doc(alias = "MGetRotVec2")]
    pub fn rotation_between(from: Vector3<T>, to: Vector3<T>) -> Option<Self> {
        let from = from.normalize()?;
        let to = to.normalize()?;
        let cos = from.dot(to);
        // from × toと等しい。平行に近いときの桁落ちを避けるため、先に和か差を求める。
        let cross = if cos < T::ZERO {
            from.cross(from + to)
        } else {
            from.cross(to - from)
        };
        if let Some(axis) = cross.normalize() {
            return Some(Self::from_unit_axis(axis, cross.size(), cos));
        }
        if cos > T::ZERO {
            return Some(Self::IDENTITY);
        }
        let axis = perpendicular(from)?;
        Some(Self::from_unit_axis(axis, T::ZERO, -T::ONE))
    }

    /// ロドリゲスの回転公式。
    fn from_unit_axis(axis: Vector3<T>, sin: T, cos: T) -> Self {
        let Vector3 { x, y, z } = axis;
        let s = axis * sin;
        let t = axis * (T::ONE - cos);
        let o = T::ZERO;
        Self::new([
            [t.x * x + cos, t.x * y + s.z, t.x * z - s.y, o],
            [t.y * x - s.z, t.y * y + cos, t.y * z + s.x, o],
            [t.z * x + s.y, t.z * y - s.x, t.z * z + cos, o],
            [o, o, o, T::ONE],
        ])
    }

    /// 3本の軸と原点で表した座標系から、元の座標系へ変換する行列を作ります。
    ///
    /// 変換後の座標は`x_axis * x + y_axis * y + z_axis * z + position`です。
    #[doc(alias = "MGetAxis1")]
    #[doc(alias = "MGetAxis2")]
    pub const fn from_axes(
        x_axis: Vector3<T>,
        y_axis: Vector3<T>,
        z_axis: Vector3<T>,
        position: Vector3<T>,
    ) -> Self {
        let o = T::ZERO;
        Self::new([
            [x_axis.x, x_axis.y, x_axis.z, o],
            [y_axis.x, y_axis.y, y_axis.z, o],
            [z_axis.x, z_axis.y, z_axis.z, o],
            [position.x, position.y, position.z, T::ONE],
        ])
    }

    /// 座標を、`position`を原点とする3本の軸に投影する行列を作ります。
    ///
    /// 変換後の各成分は、`座標 - position`と各軸の内積です。
    /// 軸が互いに垂直で長さが1なら、[`from_axes`](Self::from_axes)の逆行列です。
    pub fn to_axes(
        x_axis: Vector3<T>,
        y_axis: Vector3<T>,
        z_axis: Vector3<T>,
        position: Vector3<T>,
    ) -> Self {
        let o = T::ZERO;
        Self::new([
            [x_axis.x, y_axis.x, z_axis.x, o],
            [x_axis.y, y_axis.y, z_axis.y, o],
            [x_axis.z, y_axis.z, z_axis.z, o],
            [
                -position.dot(x_axis),
                -position.dot(y_axis),
                -position.dot(z_axis),
                T::ONE,
            ],
        ])
    }

    /// 転置行列を返します。
    #[doc(alias = "CreateTransposeMatrix")]
    #[doc(alias = "MTranspose")]
    pub fn transpose(&self) -> Self {
        Self::new(from_fn(|row| from_fn(|column| self.m[column][row])))
    }

    /// 逆行列を返します。
    ///
    /// 次のどれかのときは`None`です。
    ///
    /// - 逆行列がない。要素の丸め誤差のために、行列式が0の行列と区別できない場合を含みます。
    ///   ただし、丸めを重ねて合成した行列では、特異でもまれに検出できず、巨大な要素の行列を返します。
    /// - 行列式か結果を表せない
    ///
    /// `f32`の行列では、クリップ面の手前までの距離に比べて視点の座標が極端に大きいビュー行列と射影行列の積も、
    /// 特異な行列と区別できないことがあります。その場合は`f64`の行列で計算してください。
    ///
    /// 計算は`f64`で行います。要素の積が`f64`の正規化数の範囲を外れるほど極端な値では、精度が落ちます。
    ///
    /// ```
    /// use dxrust_core::math::{Matrix, Vector};
    ///
    /// let matrix = Matrix::translation(Vector::new(1.0, 2.0, 3.0));
    /// let expected = Matrix::translation(Vector::new(-1.0, -2.0, -3.0));
    /// assert_eq!(matrix.inverse(), Some(expected));
    /// assert_eq!(Matrix::scaling(Vector::new(1.0, 0.0, 1.0)).inverse(), None);
    /// ```
    #[doc(alias = "CreateInverseMatrix")]
    #[doc(alias = "MInverse")]
    pub fn inverse(&self) -> Option<Self> {
        let m = self.m.map(|row| row.map(T::to_f64));
        let (s, c, determinant) = laplace_expansion(&m, -1.0);
        // 符号をすべて正にした展開は、行列式の各項の絶対値の和になる。
        let magnitude = laplace_expansion(&m.map(|row| row.map(f64::abs)), 1.0).2;
        // 展開の各項の丸めは10回以下(1回の誤差はEPSILONの半分)なので、計算の誤差は8 * f64::EPSILON倍を超えない。
        // 要素が1回ずつ丸められていると、4つの要素の積である各項に、2 * T::EPSILON倍までの誤差がある。
        // 行列を合成したときの丸めも含めるため、その2倍を見込む。
        let error = magnitude * (4.0 * T::EPSILON.to_f64() + 8.0 * f64::EPSILON);
        if !magnitude.is_normal() || determinant.abs() <= error {
            return None;
        }

        // 各行は、小行列式から求めた余因子行列の転置の行。
        let cofactor = |row: usize, minors: &[f64; 6], column: usize| {
            let r = &m[row];
            match column {
                0 => r[1] * minors[5] - r[2] * minors[4] + r[3] * minors[3],
                1 => -r[0] * minors[5] + r[2] * minors[2] - r[3] * minors[1],
                2 => r[0] * minors[4] - r[1] * minors[2] + r[3] * minors[0],
                _ => -r[0] * minors[3] + r[1] * minors[1] - r[2] * minors[0],
            }
        };
        let result = from_fn(|row| {
            [
                cofactor(1, &c, row),
                -cofactor(0, &c, row),
                cofactor(3, &s, row),
                -cofactor(2, &s, row),
            ]
            .map(|value| T::from_f64(value / determinant))
        });
        Self::new(result).finite()
    }

    /// 拡大の成分として、X軸、Y軸、Z軸の倍率を返します。
    ///
    /// 各列の先頭3要素の長さです。回転してから拡大する行列(`回転 * 拡大`)では、拡大の倍率と一致します。
    /// 軸ごとに倍率が違う`拡大 * 回転`の行列では、一致しません。
    #[doc(alias = "MGetSize")]
    pub fn size(&self) -> Vector3<T> {
        let column = |i: usize| Vector3::new(self.m[0][i], self.m[1][i], self.m[2][i]).size();
        Vector3::new(column(0), column(1), column(2))
    }

    /// 左上の3行3列だけを残し、ほかを単位行列と同じにした行列を返します。
    ///
    /// 拡大の成分は取り除きません。
    #[doc(alias = "MGetRotElem")]
    pub const fn rotation_element(&self) -> Self {
        let m = &self.m;
        let o = T::ZERO;
        Self::new([
            [m[0][0], m[0][1], m[0][2], o],
            [m[1][0], m[1][1], m[1][2], o],
            [m[2][0], m[2][1], m[2][2], o],
            [o, o, o, T::ONE],
        ])
    }

    /// 平行移動の成分を返します。
    #[doc(alias = "MGetTranslateElem")]
    pub const fn translation_element(&self) -> Vector3<T> {
        let row = &self.m[3];
        Vector3::new(row[0], row[1], row[2])
    }

    /// すべての要素が有限なら`Some`を返す。
    pub(super) fn finite(self) -> Option<Self> {
        self.m
            .iter()
            .flatten()
            .all(|value| value.is_finite())
            .then_some(self)
    }
}

/// 上の2行と下の2行の2次の小行列式と、4次の行列式を返す。
///
/// 小行列式の列の組は、順に(0,1)、(0,2)、(0,3)、(1,2)、(1,3)、(2,3)。
/// `sign`は負の項に掛ける符号で、行列式を求めるときは-1にする。
fn laplace_expansion(m: &[[f64; 4]; 4], sign: f64) -> ([f64; 6], [f64; 6], f64) {
    const COLUMNS: [(usize, usize); 6] = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];
    let minors =
        |a: &[f64; 4], b: &[f64; 4]| COLUMNS.map(|(i, j)| a[i] * b[j] + sign * a[j] * b[i]);
    let s = minors(&m[0], &m[1]);
    let c = minors(&m[2], &m[3]);
    let determinant = s[0] * c[5]
        + sign * s[1] * c[4]
        + s[2] * c[3]
        + s[3] * c[2]
        + sign * s[4] * c[1]
        + s[5] * c[0];
    (s, c, determinant)
}

/// 単位ベクトルに垂直な単位ベクトルを1つ返す。
fn perpendicular<T: Real>(unit: Vector3<T>) -> Option<Vector3<T>> {
    let (o, one) = (T::ZERO, T::ONE);
    // 垂直に近い座標軸を選び、unitに平行な成分を除く。
    let base = if unit.x.abs() < T::from_f64(0.9) {
        Vector3::new(one, o, o)
    } else {
        Vector3::new(o, one, o)
    };
    (base - unit * base.dot(unit)).normalize()
}

/// 単位行列です。
impl<T: Real> Default for Matrix4<T> {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// 要素ごとに足します。
impl<T: Real> Add for Matrix4<T> {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self::new(from_fn(|row| {
            from_fn(|column| self.m[row][column] + other.m[row][column])
        }))
    }
}

/// 行列の積です。左の変換を先に適用します。
impl<T: Real> Mul for Matrix4<T> {
    type Output = Self;

    fn mul(self, other: Self) -> Self {
        Self::new(self.m.map(|row| {
            from_fn(|column| {
                row[0] * other.m[0][column]
                    + row[1] * other.m[1][column]
                    + row[2] * other.m[2][column]
                    + row[3] * other.m[3][column]
            })
        }))
    }
}

/// 16個のすべての要素に同じ値を掛けます。
impl<T: Real> Mul<T> for Matrix4<T> {
    type Output = Self;

    fn mul(self, scale: T) -> Self {
        Self::new(self.m.map(|row| row.map(|value| value * scale)))
    }
}

impl From<Matrix4<f32>> for Matrix4<f64> {
    fn from(value: Matrix4<f32>) -> Self {
        Self::new(value.m.map(|row| row.map(f64::from)))
    }
}

impl Matrix4<f64> {
    /// `f32`の行列に変換します。
    ///
    /// 各要素を最も近い`f32`に丸めます。`f32`の範囲を超える値は無限大になります。
    #[doc(alias = "ConvertMatrixDtoF")]
    pub fn to_f32(self) -> Matrix4<f32> {
        Matrix4::new(self.m.map(|row| row.map(|value| value as f32)))
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, PI};

    use super::*;
    use crate::math::{
        RotationOrder,
        test_util::{assert_matrix, assert_near, assert_vector, matrix, real, test_both, vector},
    };

    /// 行列式が22の、どの行と列も異なる行列。
    const SOURCE: [[f64; 4]; 4] = [
        [2.0, 1.0, 0.0, 3.0],
        [-1.0, 4.0, 2.0, 0.0],
        [0.0, 5.0, 1.0, -2.0],
        [3.0, 0.0, -1.0, 1.0],
    ];

    test_both! {
        fn 単位行列<T>() {
            let expected = matrix([
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]);
            assert_eq!(Matrix4::<T>::IDENTITY, expected);
            assert_eq!(Matrix4::<T>::default(), expected);
        }

        fn 拡大と平行移動の要素の位置<T>() {
            assert_eq!(
                Matrix4::<T>::scaling(vector(2.0, 3.0, 4.0)),
                matrix([
                    [2.0, 0.0, 0.0, 0.0],
                    [0.0, 3.0, 0.0, 0.0],
                    [0.0, 0.0, 4.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ])
            );
            assert_eq!(
                Matrix4::<T>::translation(vector(2.0, 3.0, 4.0)),
                matrix([
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [2.0, 3.0, 4.0, 1.0],
                ])
            );
        }

        fn 座標軸の回転<T>() {
            // 原典のCreateRotationXMatrixDなどと同じ要素の配置。
            let (s, c) = 0.3_f64.sin_cos();
            assert_matrix(
                Matrix4::<T>::rotation_x(real(0.3)),
                [[1.0, 0.0, 0.0, 0.0], [0.0, c, s, 0.0], [0.0, -s, c, 0.0], [0.0, 0.0, 0.0, 1.0]],
            );
            assert_matrix(
                Matrix4::<T>::rotation_y(real(0.3)),
                [[c, 0.0, -s, 0.0], [0.0, 1.0, 0.0, 0.0], [s, 0.0, c, 0.0], [0.0, 0.0, 0.0, 1.0]],
            );
            assert_matrix(
                Matrix4::<T>::rotation_z(real(0.3)),
                [[c, s, 0.0, 0.0], [-s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
            );
        }

        fn 任意の軸の回転<T>() {
            // 原典のMGetRotAxisDの結果。
            let expected = [
                [0.7566164951551326, 0.6226724121253617, -0.19952580393810387, 0.0],
                [-0.6526273050293454, 0.7004510709601632, -0.2888700363846931, 0.0],
                [-0.04011333929376548, 0.34877982219266046, 0.9363458525790347, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ];
            for scale in [1.0, 1e-5, 1e5] {
                let axis = vector::<T>(-2.0, 0.5, 4.0) * real(scale);
                assert_matrix(Matrix4::rotation_axis(axis, real(0.8)).unwrap(), expected);
            }
        }

        fn 座標軸を渡すと座標軸の回転と一致する<T>() {
            let angle = real::<T>(0.3);
            for (axis, expected) in [
                (vector(1.0, 0.0, 0.0), Matrix4::rotation_x(real(0.3))),
                (vector(0.0, 1.0, 0.0), Matrix4::rotation_y(real(0.3))),
                (vector(0.0, 0.0, 1.0), Matrix4::<f64>::rotation_z(0.3)),
            ] {
                assert_matrix(Matrix4::rotation_axis(axis, angle).unwrap(), expected.m);
            }
        }

        fn 正規化できない軸の回転はnone<T>() {
            assert_eq!(Matrix4::<T>::rotation_axis(vector(0.0, 0.0, 0.0), real(1.0)), None);
            assert_eq!(Matrix4::<T>::rotation_axis(vector(0.0, f64::NAN, 0.0), real(1.0)), None);
        }

        fn 向きを変える回転<T>() {
            // 原典のMGetRotVec2Dの結果。
            let expected = [
                [0.7434458909260301, 0.12858334511568376, 0.6563189244750319, 0.0],
                [-0.405939138709165, 0.8666558684646726, 0.2900362413902883, 0.0],
                [-0.5315088173579654, -0.4820517908011599, 0.6965087566255947, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ];
            // 原典が平行とみなす小さなベクトルでも、向きだけで決まる。
            for scale in [1.0, 1e-3] {
                let from = vector::<T>(1.0, 2.0, 3.0) * real(scale);
                let rotation = Matrix4::rotation_between(from, vector(-2.0, 0.5, 4.0)).unwrap();
                assert_matrix(rotation, expected);
            }
        }

        fn 鈍角の向きを変える回転<T>() {
            // X軸からX軸の負の側へ、Z軸を中心に3π/4回す。
            let rotation =
                Matrix4::<T>::rotation_between(vector(2.0, 0.0, 0.0), vector(-1.0, 1.0, 0.0)).unwrap();
            assert_matrix(rotation, Matrix4::<f64>::rotation_z(PI * 0.75).m);
        }

        fn 平行な向きの回転<T>() {
            let v = vector::<T>(1.0, 2.0, 3.0);
            assert_eq!(Matrix4::rotation_between(v, v), Some(Matrix4::IDENTITY));
            // 原典と同じく、X軸に垂直ならX軸を中心に半回転する。
            let half_turn = Matrix4::<T>::rotation_between(vector(0.0, 0.0, 1.0), vector(0.0, 0.0, -1.0));
            assert_eq!(half_turn, Some(Matrix4::scaling(vector(1.0, -1.0, -1.0))));
        }

        fn 正反対とその近くでも向きが一致する<T>() {
            let sources = [
                (1.0, 0.0, 0.0),
                (-1.0, 0.0, 0.0),
                (0.0, 1.0, 0.0),
                (0.0, 0.0, 1.0),
                (1.0, 2.0, 3.0),
                (-0.95, 0.1, 0.2),
            ];
            for (x, y, z) in sources {
                for offset in [0.0, 1e-7, 1e-5, 1e-3] {
                    for sign in [1.0, -1.0] {
                        let from = vector::<T>(x, y, z);
                        let to = vector::<T>(sign * x + offset, sign * y - offset, sign * z + offset);
                        let m = Matrix4::rotation_between(from, to).unwrap();
                        let length = to_f64(to).size();
                        let expected = to_f64(to).divide(length);
                        assert_vector(
                            from.normalize().unwrap().transform(&m),
                            [expected.x, expected.y, expected.z],
                        );
                        // 回転行列なので、転置との積は単位行列、行列式は1。
                        assert_matrix(m * m.transpose(), Matrix4::<f64>::IDENTITY.m);
                        let z_axis = vector::<T>(1.0, 0.0, 0.0)
                            .transform(&m)
                            .cross(vector(0.0, 1.0, 0.0).transform(&m));
                        assert_near(z_axis.dot(vector(0.0, 0.0, 1.0).transform(&m)), 1.0);
                    }
                }
            }
        }

        fn 向きが決まらなければnone<T>() {
            let (zero, x) = (vector::<T>(0.0, 0.0, 0.0), vector(1.0, 0.0, 0.0));
            assert_eq!(Matrix4::rotation_between(zero, x), None);
            assert_eq!(Matrix4::rotation_between(x, zero), None);
        }

        fn 軸を並べた行列<T>() {
            let (x, y, z) = (vector::<T>(1.0, 2.0, 3.0), vector(-2.0, 0.5, 4.0), vector(4.0, 5.0, -6.0));
            let position = vector(7.0, 8.0, 9.0);
            assert_eq!(
                Matrix4::from_axes(x, y, z, position),
                matrix([
                    [1.0, 2.0, 3.0, 0.0],
                    [-2.0, 0.5, 4.0, 0.0],
                    [4.0, 5.0, -6.0, 0.0],
                    [7.0, 8.0, 9.0, 1.0],
                ])
            );
            // 平行移動の成分は、positionと各軸の内積の符号を変えた値。
            assert_eq!(
                Matrix4::to_axes(x, y, z, position),
                matrix([
                    [1.0, -2.0, 4.0, 0.0],
                    [2.0, 0.5, 5.0, 0.0],
                    [3.0, 4.0, -6.0, 0.0],
                    [-50.0, -26.0, -14.0, 1.0],
                ])
            );
        }

        fn 積と和と倍率<T>() {
            let a = matrix::<T>(SOURCE);
            let b = matrix([
                [1.0, 2.0, 3.0, 4.0],
                [5.0, 6.0, 7.0, 8.0],
                [9.0, 10.0, 11.0, 12.0],
                [13.0, 14.0, 15.0, 16.0],
            ]);
            assert_eq!(
                a * b,
                matrix([
                    [46.0, 52.0, 58.0, 64.0],
                    [37.0, 42.0, 47.0, 52.0],
                    [8.0, 12.0, 16.0, 20.0],
                    [7.0, 10.0, 13.0, 16.0],
                ])
            );
            assert_eq!(a * Matrix4::IDENTITY, a);
            assert_eq!(
                a + b,
                matrix([
                    [3.0, 3.0, 3.0, 7.0],
                    [4.0, 10.0, 9.0, 8.0],
                    [9.0, 15.0, 12.0, 10.0],
                    [16.0, 14.0, 14.0, 17.0],
                ])
            );
            assert_eq!(
                a * real::<T>(-2.0),
                matrix([
                    [-4.0, -2.0, 0.0, -6.0],
                    [2.0, -8.0, -4.0, 0.0],
                    [0.0, -10.0, -2.0, 4.0],
                    [-6.0, 0.0, 2.0, -2.0],
                ])
            );
        }

        fn 転置<T>() {
            assert_eq!(
                matrix::<T>(SOURCE).transpose(),
                matrix([
                    [2.0, -1.0, 0.0, 3.0],
                    [1.0, 4.0, 5.0, 0.0],
                    [0.0, 2.0, 1.0, -1.0],
                    [3.0, 0.0, -2.0, 1.0],
                ])
            );
        }

        fn 逆行列<T>() {
            // 原典のMInverseDの結果。22を掛けると整数になる。
            let expected = [
                [-14.0, 16.0, -10.0, 22.0],
                [11.0, -11.0, 11.0, -11.0],
                [-29.0, 41.0, -27.0, 33.0],
                [13.0, -7.0, 3.0, -11.0],
            ];
            assert_matrix(
                matrix::<T>(SOURCE).inverse().unwrap(),
                expected.map(|row| row.map(|value| value / 22.0)),
            );
        }

        fn 行列式が負の行列にも逆行列がある<T>() {
            assert_eq!(
                Matrix4::<T>::scaling(vector(-2.0, 4.0, 8.0)).inverse(),
                Some(Matrix4::scaling(vector(-0.5, 0.25, 0.125)))
            );
        }

        fn 特異に近い行列にも逆行列がある<T>() {
            // 左上は[[1, 1], [1, 1 + d]]で、逆行列は[[1 + d, -1], [-1, 1]] / d。
            // dはEPSILONの64倍なので、行列式は丸め誤差と区別できる。値は2の累乗の和なので丸めがない。
            let d = 64.0 * T::EPSILON.to_f64();
            let mut source = Matrix4::<f64>::IDENTITY.m;
            source[0] = [1.0, 1.0, 0.0, 0.0];
            source[1] = [1.0, 1.0 + d, 0.0, 0.0];
            let mut expected = Matrix4::<f64>::IDENTITY.m;
            expected[0] = [(1.0 + d) / d, -1.0 / d, 0.0, 0.0];
            expected[1] = [-1.0 / d, 1.0 / d, 0.0, 0.0];
            assert_matrix(matrix::<T>(source).inverse().unwrap(), expected);
        }

        fn 合成した特異行列の逆行列はnone<T>() {
            // Y方向をつぶす行列は、回転と平行移動を合成しても特異。要素には丸め誤差がある。
            for i in 0..1000 {
                let angle = |factor: f64| real::<T>(f64::from(i) * factor);
                let m = Matrix4::rotation_euler(RotationOrder::Xyz, angle(0.37), angle(0.73), angle(1.19))
                    * Matrix4::scaling(vector(1.0, 0.0, 1.0))
                    * Matrix4::rotation_euler(RotationOrder::Zxy, angle(0.91), angle(0.53), angle(0.29))
                    * Matrix4::translation(vector(1.0, 2.0, 3.0));
                assert_eq!(m.inverse(), None, "{i}");
            }
        }

        fn カメラの行列にも逆行列がある<T>() {
            // 遠くを見る、座標の大きいカメラ。
            let eye = vector::<T>(8000.0, 300.0, -9000.0);
            for i in 0..100 {
                let view = Matrix4::look_at_angles(eye, real(f64::from(i) * 0.7), real(0.3));
                let projection =
                    Matrix4::perspective_fov(real(1.0), real(0.1), real(1e5), real(0.75)).unwrap();
                assert!((view * projection).inverse().is_some(), "{i}");
            }
        }

        fn 小さな倍率の行列にも逆行列がある<T>() {
            // 原典は、行列式の絶対値が1e-7より小さいと失敗する。
            let scale = 2.0_f64.powi(-20);
            assert_eq!(
                Matrix4::<T>::scaling(vector(scale, scale, scale)).inverse(),
                Some(Matrix4::scaling(vector(1048576.0, 1048576.0, 1048576.0)))
            );
        }

        fn 特異行列の逆行列はnone<T>() {
            let mut same_rows = SOURCE;
            same_rows[2] = same_rows[0];
            let mut combined_rows = SOURCE;
            combined_rows[3] = [0, 1, 2, 3].map(|i| SOURCE[0][i] + 3.0 * SOURCE[1][i] - SOURCE[2][i]);
            let mut nan = SOURCE;
            nan[1][2] = f64::NAN;
            let mut infinite = SOURCE;
            infinite[0][0] = f64::INFINITY;
            for m in [[[0.0; 4]; 4], [[1.0; 4]; 4], same_rows, combined_rows, nan, infinite] {
                assert_eq!(matrix::<T>(m).inverse(), None, "{m:?}");
            }
            assert_eq!(Matrix4::<T>::scaling(vector(1.0, 0.0, 1.0)).inverse(), None);
        }

        fn 拡大率<T>() {
            // 各列の長さは√5、√42、√5。
            assert_vector(
                matrix::<T>(SOURCE).size(),
                [5.0_f64.sqrt(), 42.0_f64.sqrt(), 5.0_f64.sqrt()],
            );
            let m = Matrix4::<T>::rotation_y(real(0.4)) * Matrix4::scaling(vector(2.0, 3.0, 4.0));
            assert_vector(m.size(), [2.0, 3.0, 4.0]);
        }

        fn 回転と平行移動の成分<T>() {
            let m = matrix::<T>([
                [1.0, 2.0, 3.0, 4.0],
                [5.0, 6.0, 7.0, 8.0],
                [9.0, 10.0, 11.0, 12.0],
                [13.0, 14.0, 15.0, 16.0],
            ]);
            assert_eq!(
                m.rotation_element(),
                matrix([
                    [1.0, 2.0, 3.0, 0.0],
                    [5.0, 6.0, 7.0, 0.0],
                    [9.0, 10.0, 11.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ])
            );
            assert_eq!(m.translation_element(), vector(13.0, 14.0, 15.0));
        }

        fn 左の行列を先に適用する<T>() {
            // X軸上の点をZ軸で直角に回してY軸上に移し、さらにY方向へ動かす。
            let m = Matrix4::<T>::rotation_z(real(FRAC_PI_2)) * Matrix4::translation(vector(0.0, 5.0, 0.0));
            assert_vector(vector::<T>(2.0, 0.0, 0.0).transform(&m), [0.0, 7.0, 0.0]);
        }
    }

    /// 期待値を`f64`で計算するための変換。
    fn to_f64<T: Real>(v: Vector3<T>) -> Vector3<f64> {
        Vector3::new(v.x.to_f64(), v.y.to_f64(), v.z.to_f64())
    }

    #[test]
    fn 丸め誤差で0にならない行列式も特異とみなす() {
        // 3行目は最初の2行の和だが、f64の丸めで行列式がちょうど0になるとは限らない。
        for i in 1..50 {
            let t = f64::from(i) * 0.1;
            let a = [t, 0.3, 0.7 * t, 0.0];
            let b = [0.2, 1.1 * t, 0.9, 0.0];
            let m = [
                a,
                b,
                from_fn(|column| a[column] + b[column]),
                [0.0, 0.0, 0.0, 1.0],
            ];
            assert_eq!(MatrixD::new(m).inverse(), None, "{t}");
        }
    }

    #[test]
    fn 表せない逆行列はnone() {
        // 行列式の1e-315は非正規化数で、精度が足りない。
        let scale = 1e-105;
        assert_eq!(
            MatrixD::scaling(Vector3::new(scale, scale, scale)).inverse(),
            None
        );
        // 逆数の1e39は、f32の範囲を超える。
        assert_eq!(
            Matrix::scaling(Vector3::new(1e-39, 1.0, 1.0)).inverse(),
            None
        );
        // 行列式が、f64の範囲を外れる。
        assert_eq!(
            MatrixD::scaling(Vector3::new(1e-110, 1e-110, 1e-110)).inverse(),
            None
        );
        assert_eq!(
            MatrixD::scaling(Vector3::new(1e110, 1e110, 1e110)).inverse(),
            None
        );
    }

    #[test]
    fn 精度を変換する() {
        let mut double = SOURCE;
        double[1][2] = 0.1;
        let single = MatrixD::new(double).to_f32();
        assert_eq!(single.m[1][2], 0.1_f32);
        double[1][2] = f64::from(0.1_f32);
        assert_eq!(MatrixD::from(single), MatrixD::new(double));
    }

    #[test]
    fn メモリ上の配置は原典の構造体と同じ() {
        assert_eq!(size_of::<Matrix>(), 64);
        assert_eq!(size_of::<MatrixD>(), 128);
    }
}
