//! 逆離散コサイン変換(仕様の7.9.3節)。
//!
//! 結果が1でも違うと後のフレームに広がるため、整数の計算の順と、途中で16ビットに切り詰める場所は、仕様どおりにする。

/// 角度がπ/16のi倍の余弦。65536倍して整数にしたもの。正弦は、逆の順の余弦と等しい。
const C1: i32 = 64277;
const C2: i32 = 60547;
const C3: i32 = 54491;
const C4: i32 = 46341;
const C5: i32 = 36410;
const C6: i32 = 25080;
const C7: i32 = 12785;

fn scale(value: i32, factor: i32) -> i32 {
    (factor * value) >> 16
}

/// 16ビットに切り詰めてから、`C4`を掛ける。
fn scale_c4(value: i32) -> i32 {
    scale(i32::from(value as i16), C4)
}

fn transform(y: [i16; 8]) -> [i16; 8] {
    let y = y.map(i32::from);
    // 偶数番目の係数。
    let t0 = scale_c4(y[0] + y[4]);
    let t1 = scale_c4(y[0] - y[4]);
    let t2 = scale(y[2], C6) - scale(y[6], C2);
    let t3 = scale(y[2], C2) + scale(y[6], C6);
    let even = [t0 + t3, t1 + t2, t1 - t2, t0 - t3];
    // 奇数番目の係数。
    let t4 = scale(y[1], C7) - scale(y[7], C1);
    let t5 = scale(y[5], C3) - scale(y[3], C5);
    let t6 = scale(y[5], C5) + scale(y[3], C3);
    let t7 = scale(y[1], C1) + scale(y[7], C7);
    let t5_scaled = scale_c4(t4 - t5);
    let t6_scaled = scale_c4(t7 - t6);
    let odd = [
        t7 + t6,
        t6_scaled + t5_scaled,
        t6_scaled - t5_scaled,
        t4 + t5,
    ];
    std::array::from_fn(|index| {
        let value = if index < 4 {
            even[index] + odd[index]
        } else {
            even[7 - index] - odd[7 - index]
        };
        value as i16
    })
}

/// 自然な順の係数から、残差を求める。
pub(super) fn inverse_dct(coefficients: &[i16; 64]) -> [i16; 64] {
    let mut rows = [[0; 8]; 8];
    for (row, input) in rows.iter_mut().zip(coefficients.as_chunks::<8>().0) {
        // ほとんどのブロックは、多くの行が0だけになる。
        if *input != [0; 8] {
            *row = transform(*input);
        }
    }
    let mut residual = [0; 64];
    for column in 0..8 {
        let output = transform(rows.map(|row| row[column]));
        for (row, value) in output.into_iter().enumerate() {
            residual[row * 8 + column] = ((i32::from(value) + 8) >> 4) as i16;
        }
    }
    residual
}
