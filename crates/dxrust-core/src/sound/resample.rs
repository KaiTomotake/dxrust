//! 波形の標本の数を変える。同じ周波数で再生すると、長さとともに音程が変わる。
//!
//! 原典と同じく、窓をかけたsinc関数で補間する。

use super::soft_sound::try_vec;
use crate::SoundDataError;

/// 補間に使う範囲の片側の長さ。元の標本の数(標本を減らすときは、減らした後の標本の数)で表す。原典と同じ。
const RADIUS: usize = 64;

/// 係数の表の、1標本当たりの分割数。表の間は直線で補い、その誤差は200万分の4に収まる。
const DIVISIONS: usize = 512;

/// 0から`RADIUS`までの係数の表。
fn kernel() -> Vec<f32> {
    (0..=RADIUS * DIVISIONS)
        .map(|index| {
            let x = index as f64 / DIVISIONS as f64;
            if index == 0 {
                return 1.0;
            }
            let angle = std::f64::consts::PI * x;
            let window = 0.5 + 0.5 * (angle / RADIUS as f64).cos();
            (angle.sin() / angle * window) as f32
        })
        .collect()
}

/// `source`の標本の数を`dest_len`に変える。
pub(super) fn resample(source: &[f32], dest_len: usize) -> Result<Vec<f32>, SoundDataError> {
    let mut dest = try_vec(dest_len, 0.0)?;
    if source.len() == dest_len {
        dest.copy_from_slice(source);
        return Ok(dest);
    }
    let kernel = kernel();
    // 標本を減らすときは、減らした後に表せない高い音を取り除く。
    let scale = (dest_len as f64 / source.len() as f64).min(1.0);
    let radius = RADIUS as f64 / scale;
    for (index, dest) in dest.iter_mut().enumerate() {
        let numerator = index as u128 * source.len() as u128;
        let whole = (numerator / dest_len as u128) as usize;
        let fraction = (numerator % dest_len as u128) as f64 / dest_len as f64;
        let start = whole.saturating_sub(radius as usize);
        let end = whole
            .saturating_add(radius as usize)
            .saturating_add(2)
            .min(source.len());
        let mut sum = 0.0;
        for (offset, sample) in source[start..end].iter().enumerate() {
            let distance = (offset as f64 - (whole - start) as f64 - fraction).abs() * scale;
            let at = distance * DIVISIONS as f64;
            let at_whole = at as usize;
            if let Some(&[now, next]) = kernel.get(at_whole..at_whole + 2) {
                let weight = f64::from(now) + f64::from(next - now) * (at - at_whole as f64);
                sum += f64::from(*sample) * weight;
            }
        }
        *dest = (sum * scale) as f32;
    }
    Ok(dest)
}
