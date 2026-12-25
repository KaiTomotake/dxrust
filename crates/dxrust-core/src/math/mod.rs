//! ベクトル、行列、クォータニオンの計算です。
//!
//! # 型
//!
//! 計算は、[`f32`]と[`f64`]のどちらでも使える型で定義しています。
//! 通常は、DxLibの型に対応する次の別名を使います。
//!
//! | DxLib | 別名 | 定義 |
//! |---|---|---|
//! | `VECTOR` | [`Vector`] | [`Vector3<f32>`] |
//! | `VECTOR_D` | [`VectorD`] | [`Vector3<f64>`] |
//! | `MATRIX` | [`Matrix`] | [`Matrix4<f32>`] |
//! | `MATRIX_D` | [`MatrixD`] | [`Matrix4<f64>`] |
//! | `FLOAT2` | [`Float2`] | [`Vector2<f32>`] |
//! | `FLOAT4` | [`Float4`] | [`Vector4<f32>`] |
//! | `DOUBLE4` | [`Double4`] | [`Vector4<f64>`] |
//! | クォータニオンとして使う`FLOAT4` | [`Quaternion`] | [`Quat<f32>`] |
//! | クォータニオンとして使う`DOUBLE4` | [`QuaternionD`] | [`Quat<f64>`] |
//!
//! # DxLibの関数との対応
//!
//! メソッドは、DxLibの関数名で検索すると見つかります。末尾に`D`が付く[`f64`]版にも、同じメソッドを使います。
//! 演算子などを使うものは、次のとおりです。
//!
//! | DxLib | 使うもの |
//! |---|---|
//! | `VGet`、`F2Get`、`F4Get`、`D4Get` | 各型の`new` |
//! | `VAdd`、`VSub`、`VScale`、`VectorAdd`、`VectorSub`、`VectorScale`と、`F2…`、`F4…`、`D4…` | `+`、`-`、`*` |
//! | `MMult`、`MAdd`、`MScale`、`CreateMultiplyMatrix`、`QTCross` | `*`、`+`、`*`、`*`、`*` |
//! | `VConvFtoD`、`VectorConvertFtoD`、`ConvertMatrixFtoD` | [`From`] |
//! | `VConvDtoF`、`VectorConvertDtoF`、`ConvertMatrixDtoF` | 各型の`to_f32` |
//!
//! # 行列の規約
//!
//! DxLibと同じく、行ベクトルを行列の左から掛けます。平行移動の成分は`m[3][0]`、`m[3][1]`、`m[3][2]`にあります。
//! `a * b`は、`a`、`b`の順に適用する変換です。
//!
//! ```
//! use dxrust_core::math::{Matrix, Vector};
//!
//! // 2倍に拡大してから、X方向に10動かします。
//! let matrix = Matrix::scaling(Vector::new(2.0, 2.0, 2.0))
//!     * Matrix::translation(Vector::new(10.0, 0.0, 0.0));
//! let position = Vector::new(1.0, 2.0, 3.0).transform(&matrix);
//! assert_eq!(position, Vector::new(12.0, 4.0, 6.0));
//! ```
//!
//! # 角度
//!
//! 単位はラジアンです。
//!
//! # 計算できない場合
//!
//! 長さが0のベクトルの正規化のように、失敗の原因が1つに決まる計算は[`Option`]を返します。
//! 引数に複数の条件がある計算は、原因を示す[`Error`](crate::Error)を返します。
//! それ以外の計算に無限大やNaNを渡すと、IEEE 754の規則に従って結果に伝わります。

mod euler;
mod matrix;
mod projection;
mod quaternion;
mod real;
#[cfg(test)]
pub(crate) mod test_util;
mod vector;

pub use euler::{EulerAngles, RotationOrder};
pub use matrix::{Matrix, Matrix4, MatrixD};
pub use quaternion::{Quat, Quaternion, QuaternionD};
pub use real::Real;
pub use vector::{Double4, Float2, Float4, Vector, Vector2, Vector3, Vector4, VectorD};
