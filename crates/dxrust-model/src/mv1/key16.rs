//! アニメーションのキーを16ビットの整数で記録するときの、最小値と刻みの幅の変換です。
//!
//! 最小値と刻みは、それぞれ1バイトで記録します。

/// 10の累乗の大きさの表。原典と同じ`f32`の値を得るために使う。
const POWERS: [f32; 16] = [
    1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
];
/// 10の累乗の逆数の表。
const INVERSE_POWERS: [f32; 16] = [
    1.0, 1e-1, 1e-2, 1e-3, 1e-4, 1e-5, 1e-6, 1e-7, 1e-8, 1e-9, 1e-10, 1e-11, 1e-12, 1e-13, 1e-14,
    1e-15,
];

/// 最小値を表すバイトを、値に戻す。
///
/// 下位5ビットが10の累乗の指数、ビット5が指数の符号、ビット6が値の符号。ビット7があれば0を表す。
/// 指数が15を超えるバイトは不正。
pub fn decode_min(byte: u8) -> Option<f32> {
    if byte & 0x80 != 0 {
        return Some(0.0);
    }
    let table = if byte & 0x20 != 0 {
        &INVERSE_POWERS
    } else {
        &POWERS
    };
    let value = *table.get(usize::from(byte & 0x1f))?;
    Some(if byte & 0x40 != 0 { -value } else { value })
}

/// 刻みの幅を表すバイトを、値に戻す。
///
/// 下位4ビットが仮数、その上の3ビットが10の累乗の指数、最上位ビットが指数の符号。
pub fn decode_unit(byte: u8) -> f32 {
    let table = if byte & 0x80 != 0 {
        &INVERSE_POWERS
    } else {
        &POWERS
    };
    table[usize::from(byte >> 4 & 7)] * f32::from(byte & 0xf)
}

/// 16ビットの整数で記録するための、最小値と刻みの幅。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyRange {
    pub min_byte: u8,
    pub unit_byte: u8,
    min: f32,
    unit: f32,
}

/// 刻みの数の上限。整数の最大値の65535より小さくし、丸めの誤差であふれないようにする。
const STEP_MAX: f32 = 60000.0;

impl KeyRange {
    /// `values`を全て表せる、最も細かい刻みを選ぶ。
    ///
    /// 範囲が広すぎるか、有限でない値があり、表せないときは`None`を返す。
    pub fn new(values: &[f32]) -> Option<Self> {
        if values.is_empty() || !values.iter().all(|value| value.is_finite()) {
            return None;
        }
        let lowest = values.iter().copied().fold(f32::INFINITY, f32::min);
        let highest = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let (min_byte, min) = (0..=0x80)
            .filter_map(|byte| Some((byte, decode_min(byte)?)))
            .filter(|&(_, min)| min <= lowest)
            .max_by(|(_, a), (_, b)| a.total_cmp(b))?;
        let step = (highest - min) / STEP_MAX;
        let (unit_byte, unit) = (0..=u8::MAX)
            .map(|byte| (byte, decode_unit(byte)))
            .filter(|&(_, unit)| unit > 0.0 && unit >= step)
            .min_by(|(_, a), (_, b)| a.total_cmp(b))?;
        Some(Self {
            min_byte,
            unit_byte,
            min,
            unit,
        })
    }

    /// 最も近い整数にする。
    pub fn encode(self, value: f32) -> u16 {
        ((value - self.min) / self.unit).round() as u16
    }
}
