//! 高速フーリエ変換による周波数の解析。

use std::{f64::consts::TAU, ops::RangeInclusive};

/// 一度に変換できる標本の数。2のべき乗に限る。原典と同じ。
pub(super) const SAMPLE_NUM: RangeInclusive<usize> = 16..=65536;

/// 実数の列を変換し、周波数が0から標本化周波数の半分までの成分を、`samples.len() / 2`個返す。
///
/// 値は実部と虚部の組で、振幅が1の正弦波の成分の大きさが1になるように割ってある。`samples`の長さは
/// 2のべき乗でなければならない。
pub(super) fn spectrum(samples: &[f32]) -> Vec<[f64; 2]> {
    let len = samples.len();
    debug_assert!(len.is_power_of_two() && len >= 2);
    let shift = usize::BITS - len.trailing_zeros();
    let mut values: Vec<[f64; 2]> = (0..len)
        .map(|index| [f64::from(samples[index.reverse_bits() >> shift]), 0.0])
        .collect();
    let twiddles: Vec<[f64; 2]> = (0..len / 2)
        .map(|index| {
            let (sin, cos) = (TAU * index as f64 / len as f64).sin_cos();
            [cos, -sin]
        })
        .collect();

    let mut half = 1;
    while half < len {
        for block in values.chunks_exact_mut(half * 2) {
            let (low, high) = block.split_at_mut(half);
            let twiddles = twiddles.iter().step_by(len / 2 / half);
            for ((low, high), w) in low.iter_mut().zip(high).zip(twiddles) {
                let a = *low;
                let b = [
                    high[0] * w[0] - high[1] * w[1],
                    high[0] * w[1] + high[1] * w[0],
                ];
                *low = [a[0] + b[0], a[1] + b[1]];
                *high = [a[0] - b[0], a[1] - b[1]];
            }
        }
        half *= 2;
    }

    values.truncate(len / 2);
    let divisor = (len / 2) as f64;
    for value in values.as_flattened_mut() {
        *value /= divisor;
    }
    values
}

/// `source`を`dest`の長さに等分し、それぞれの範囲の平均を書き込む。範囲の端が値の途中にあれば、含む割合で重み付けする。
pub(super) fn average_into(source: impl Fn(usize) -> f64, source_len: usize, dest: &mut [f32]) {
    // `source`の1つの幅を`dest_len`、`dest`の1つの幅を`source_len`とする整数の座標で計算する。
    let dest_len = dest.len() as u128;
    let width = source_len as u128;
    for (index, dest) in dest.iter_mut().enumerate() {
        let start = index as u128 * width;
        let end = start + width;
        let mut sum = 0.0;
        let mut position = start;
        while position < end {
            let at = position / dest_len;
            let next = ((at + 1) * dest_len).min(end);
            sum += source(at as usize) * (next - position) as f64;
            position = next;
        }
        *dest = (sum / width as f64) as f32;
    }
}
