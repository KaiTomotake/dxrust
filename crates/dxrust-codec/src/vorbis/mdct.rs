//! 逆修正離散コサイン変換。

use std::f64::consts::{PI, TAU};

type Complex = [f32; 2];

/// 決まった大きさのブロックの逆変換。
///
/// `N`個の出力`y`と`N / 2`個の入力`x`の関係は、
/// `y[i] = Σ x[k] cos(2π / N * (i + 1/2 + N / 4) * (k + 1/2))`である。
pub(super) struct InverseMdct {
    /// 変換の前後に掛ける値。
    rotations: Vec<Complex>,
    /// 1の累乗根。
    roots: Vec<Complex>,
    values: Vec<Complex>,
}

impl InverseMdct {
    /// `size`はブロックの大きさ。8以上の2のべき乗でなければならない。
    pub fn new(size: usize) -> Self {
        debug_assert!(size.is_power_of_two() && size >= 8);
        let half = size / 2;
        let len = size / 4;
        let unit = |angle: f64| [angle.cos() as f32, -angle.sin() as f32];
        Self {
            rotations: (0..len)
                .map(|index| unit(PI * (index as f64 + 0.125) / half as f64))
                .collect(),
            roots: (0..len / 2)
                .map(|index| unit(TAU * index as f64 / len as f64))
                .collect(),
            values: vec![[0.0; 2]; len],
        }
    }

    /// `input`を変換し、出力の前半を`first`、後半を`second`に書き込む。長さは、どれもブロックの大きさの半分。
    pub fn transform(&mut self, input: &[f32], first: &mut [f32], second: &mut [f32]) {
        let half = input.len();
        let len = self.values.len();
        debug_assert!(half == len * 2 && first.len() == half && second.len() == half);

        // 半分の大きさの複素数の変換で、4型の離散コサイン変換を求める。
        let shift = usize::BITS - len.trailing_zeros();
        for (index, &rotation) in self.rotations.iter().enumerate() {
            let value = [input[index * 2], input[half - 1 - index * 2]];
            self.values[index.reverse_bits() >> shift] = multiply(value, rotation);
        }
        self.fourier();
        // `N`個の出力は、この変換の結果を、符号を変えて折り返したもの。
        let quarter = half / 2;
        let mut put = |index: usize, value: f32| {
            if index < quarter {
                second[quarter - 1 - index] = -value;
                second[quarter + index] = -value;
            } else {
                first[index - quarter] = value;
                first[half + quarter - 1 - index] = -value;
            }
        };
        for (index, (&value, &rotation)) in self.values.iter().zip(&self.rotations).enumerate() {
            let [real, imaginary] = multiply(value, rotation);
            put(index * 2, real);
            put(half - 1 - index * 2, -imaginary);
        }
    }

    /// ビットを逆順にした番号に並べた`values`を、フーリエ変換する。
    fn fourier(&mut self) {
        let len = self.values.len();
        let mut half = 1;
        while half < len {
            for block in self.values.chunks_exact_mut(half * 2) {
                let (low, high) = block.split_at_mut(half);
                let roots = self.roots.iter().step_by(len / 2 / half);
                for ((low, high), &root) in low.iter_mut().zip(high).zip(roots) {
                    let a = *low;
                    let b = multiply(*high, root);
                    *low = [a[0] + b[0], a[1] + b[1]];
                    *high = [a[0] - b[0], a[1] - b[1]];
                }
            }
            half *= 2;
        }
    }
}

fn multiply(a: Complex, b: Complex) -> Complex {
    [a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0]]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 定義どおりの計算と一致する() {
        for size in (6..=13).map(|exponent| 1_usize << exponent) {
            let mut state = 1_u32;
            let input: Vec<f32> = (0..size / 2)
                .map(|_| {
                    state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    state as i32 as f32 / 2_147_483_648.0
                })
                .collect();
            let mut first = vec![9.0; size / 2];
            let mut second = vec![9.0; size / 2];
            InverseMdct::new(size).transform(&input, &mut first, &mut second);

            // 丸め誤差は、入力の大きさの合計に、段の数と`f32`の精度を掛けた値を超えない。
            let sum: f32 = input.iter().map(|value| value.abs()).sum();
            let limit = sum * size.ilog2() as f32 * f32::EPSILON;
            let output = first.iter().chain(&second).enumerate();
            // 大きなブロックでは、定義どおりの計算に時間がかかるため、一部だけを比べる。
            for (index, &actual) in output.step_by(size / 512 + 1) {
                let time = index as f64 + 0.5 + size as f64 / 4.0;
                let expected: f64 = input
                    .iter()
                    .enumerate()
                    .map(|(k, &value)| {
                        f64::from(value) * (TAU / size as f64 * time * (k as f64 + 0.5)).cos()
                    })
                    .sum();
                let error = (f64::from(actual) - expected).abs() as f32;
                assert!(error <= limit, "{size} {index}: {actual} {expected}");
            }
        }
    }
}
