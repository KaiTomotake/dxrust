//! 音程を変えずに、波形の長さを変える。
//!
//! 原典と同じく、波形の基本周期を探し、その長さの波形を加えるか取り除く(PICOLA)。

use super::soft_sound::try_vec;
use crate::SoundDataError;

/// 周期を求めるときの、サンプリング周波数の上限。異常に高い値のために、計算が終わらなくなるのを防ぐ。
const MAX_RATE: u32 = 384_000;

/// 周期を探す範囲。単位はサンプル数で、原典と同じ長さ。
struct Search {
    /// 比べる長さ。10ミリ秒。
    template: usize,
    /// 5ミリ秒。
    min: usize,
    /// 20ミリ秒。
    max: usize,
}

impl Search {
    fn new(samples_per_sec: u32) -> Self {
        let rate = samples_per_sec.min(MAX_RATE) as usize;
        Self {
            template: (rate / 100).max(1),
            min: (rate / 200).max(1),
            max: (rate / 50).max(1),
        }
    }

    /// `position`からの波形の周期を求める。左右がずれないように、すべてのチャンネルで共通の値とする。
    fn period(&self, channels: &[Vec<f32>], position: usize) -> usize {
        // 終わりより後は無音とみなすため、終わりを超える部分は比べない。
        let sources: Vec<_> = channels
            .iter()
            .map(|samples| &samples[position..])
            .collect();
        let mut best = (0.0, self.min);
        for period in self.min..=self.max {
            let correlation: f32 = sources
                .iter()
                .filter_map(|source| {
                    let shifted = source.get(period..)?;
                    Some(dot(
                        &source[..source.len().min(self.template)],
                        &shifted[..shifted.len().min(self.template)],
                    ))
                })
                .sum();
            if correlation > best.0 {
                best = (correlation, period);
            }
        }
        best.1
    }
}

/// 短いほうの長さまでの内積。
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let len = a.len().min(b.len());
    let (a, a_rest) = a[..len].as_chunks::<8>();
    let (b, b_rest) = b[..len].as_chunks::<8>();
    let mut sums = [0.0; 8];
    for (a, b) in a.iter().zip(b) {
        for (sum, (a, b)) in sums.iter_mut().zip(a.iter().zip(b)) {
            *sum += a * b;
        }
    }
    let rest: f32 = a_rest.iter().zip(b_rest).map(|(a, b)| a * b).sum();
    sums.iter().sum::<f32>() + rest
}

/// 各チャンネルの波形の長さを`dest_len`に変える。チャンネルの長さは、すべて同じでなければならない。
pub(super) fn time_stretch(
    mut channels: Vec<Vec<f32>>,
    dest_len: usize,
    samples_per_sec: u32,
) -> Result<Vec<Vec<f32>>, SoundDataError> {
    let search = Search::new(samples_per_sec);
    loop {
        let len = channels.first().map_or(0, Vec::len);
        if len == dest_len {
            return Ok(channels);
        }
        if len == 0 || dest_len == 0 {
            return channels.iter().map(|_| try_vec(dest_len, 0.0)).collect();
        }
        // 1度に変えられるのは2倍までなので、それを超えるときは繰り返す。
        channels = step(
            &channels,
            dest_len.clamp(len.div_ceil(2), len.saturating_mul(2)),
            &search,
        )?;
    }
}

/// 長さを、半分から2倍までの範囲で変える。
fn step(
    channels: &[Vec<f32>],
    dest_len: usize,
    search: &Search,
) -> Result<Vec<Vec<f32>>, SoundDataError> {
    let source_len = channels.first().map_or(0, Vec::len);
    let mut dest = Vec::new();
    for _ in channels {
        dest.push(try_vec(dest_len, 0.0)?);
    }
    let is_longer = dest_len > source_len;
    let difference = source_len.abs_diff(dest_len) as i128;
    let (mut from, mut to) = (0, 0);
    while from < source_len && to < dest_len {
        let period = search.period(channels, from);
        // 元の波形と作った波形の位置の比が、長さの比と等しくなるように、そのまま写す長さを決める。
        let ideal = if is_longer {
            source_len as i128 * (to + period) as i128 - dest_len as i128 * from as i128
        } else {
            dest_len as i128 * (from + period) as i128 - source_len as i128 * to as i128
        };
        // 終わりより後まで写しても結果は変わらないため、長さを限る。
        // 割り切れない分は、次に決めるときに補われる。
        let run =
            (ideal / difference).clamp(period as i128, (period + source_len) as i128) as usize;

        for (source, dest) in channels.iter().zip(&mut dest) {
            let at = |position: usize| source.get(position).copied().unwrap_or(0.0);
            // `a`から始まる波形を、`b`から始まる波形へ、1周期をかけて滑らかに移す。
            let fade = |dest: &mut [f32], a: usize, b: usize| {
                for (n, dest) in dest.iter_mut().take(period).enumerate() {
                    let ratio = n as f32 / period as f32;
                    *dest = at(a + n) * (1.0 - ratio) + at(b + n) * ratio;
                }
            };
            let copy = |dest: &mut [f32], a: usize, len: usize| {
                for (n, dest) in dest.iter_mut().take(len).enumerate() {
                    *dest = at(a + n);
                }
            };
            let mut rest = &mut dest[to..];
            if is_longer {
                copy(rest, from, period);
                rest = rest.get_mut(period..).unwrap_or_default();
                fade(rest, from + period, from);
                rest = rest.get_mut(period..).unwrap_or_default();
                copy(rest, from + period, run - period);
            } else {
                fade(rest, from, from + period);
                rest = rest.get_mut(period..).unwrap_or_default();
                copy(rest, from + 2 * period, run - period);
            }
        }
        if is_longer {
            from += run;
            to += period + run;
        } else {
            from += period + run;
            to += run;
        }
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3つ目のチャンネルの`at`と`at + period`だけに値がある波形から求めた周期。
    fn period(rate: u32, at: usize, period: usize) -> usize {
        let mut values = vec![0.0; at + period + 1];
        values[at] = 1.0;
        values[at + period] = 1.0;
        let silence = vec![0.0; values.len()];
        Search::new(rate).period(&[silence.clone(), silence, values], 0)
    }

    #[test]
    fn 決まった範囲から周期を探す() {
        // 8000Hzでは、5ミリ秒は40、20ミリ秒は160サンプル。
        for expected in [40, 41, 80, 159, 160] {
            assert_eq!(period(8000, 0, expected), expected);
        }
        // 範囲になければ、最も短い周期とする。
        assert_eq!(period(8000, 0, 39), 40);
        assert_eq!(period(8000, 0, 161), 40);
        // 10ミリ秒(80サンプル)の範囲を比べる。
        assert_eq!(period(8000, 79, 100), 100);
        assert_eq!(period(8000, 80, 100), 40);
        // 周波数の上限は384000Hzで、20ミリ秒は7680サンプル。
        for rate in [384_000, u32::MAX] {
            assert_eq!(period(rate, 0, 7680), 7680);
            assert_eq!(period(rate, 0, 7681), 1920);
        }
    }

    #[test]
    fn 短いほうの長さまでの内積を求める() {
        let a: Vec<f32> = (1..=20_u8).map(f32::from).collect();
        let b: Vec<f32> = (0..20_u8).map(|v| f32::from(v) - 7.0).collect();
        for len in 0..20 {
            // 整数なので、足す順番によらず誤差がない。
            let expected: f32 = (0..len).map(|i| (i as f32 + 1.0) * (i as f32 - 7.0)).sum();
            assert_eq!(dot(&a[..len], &b), expected, "{len}");
            assert_eq!(dot(&a, &b[..len]), expected, "{len}");
        }
    }
}
