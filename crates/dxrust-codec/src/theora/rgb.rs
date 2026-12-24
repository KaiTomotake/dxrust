//! YUVからRGBへの変換(仕様の4.2節と4.3節)。

use dxrust_core::{BaseImage, ColorData, ImageError};

use super::TheoraFrame;

/// 固定小数点数の、小数部分のビット数。3つの値の和が、32ビットに収まる。
const FRACTION_BITS: u32 = 21;

/// 仕様の色空間は、どれも輝度に同じ係数を使う。
const RED: f64 = 0.299;
const BLUE: f64 = 0.114;
const GREEN: f64 = 1.0 - RED - BLUE;

/// 値を引いて、係数を掛けた結果。
const fn table(offset: i32, factor: f64) -> [i32; 256] {
    let mut table = [0; 256];
    let mut value = 0;
    while value < 256 {
        let product = (value as i32 - offset) as f64 * factor * (1 << FRACTION_BITS) as f64;
        // 整数への変換は0の方向に切り捨てる。
        table[value] = (product + if product < 0.0 { -0.5 } else { 0.5 }) as i32;
        value += 1;
    }
    table
}

/// 輝度は16から235を、色差は128を中心とする16から240を使う。
const Y: [i32; 256] = table(16, 255.0 / 219.0);
const RED_V: [i32; 256] = table(128, 2.0 * (1.0 - RED) * 255.0 / 224.0);
const GREEN_V: [i32; 256] = table(128, -2.0 * (1.0 - RED) * RED / GREEN * 255.0 / 224.0);
const GREEN_U: [i32; 256] = table(128, -2.0 * (1.0 - BLUE) * BLUE / GREEN * 255.0 / 224.0);
const BLUE_U: [i32; 256] = table(128, 2.0 * (1.0 - BLUE) * 255.0 / 224.0);

/// 四捨五入し、0から255に収める。
fn round(value: i32) -> u8 {
    ((value + (1 << (FRACTION_BITS - 1))) >> FRACTION_BITS).clamp(0, 255) as u8
}

impl TheoraFrame<'_> {
    /// RGBに変換した画像を返します。形式は[`ColorData::XRGB8`]で、使わない1バイトは255です。
    ///
    /// 色差の画素は、補間せずに、対応するすべての輝度の画素に使います。
    /// 色の範囲を超えた値は、0か255にします。
    ///
    /// # Errors
    ///
    /// メモリが足りないときは[`ImageError::OutOfMemory`]。
    pub fn to_base_image(&self) -> Result<BaseImage, ImageError> {
        let luma = self.y();
        let mut image =
            BaseImage::new(luma.width() as u32, luma.height() as u32, ColorData::XRGB8)?;
        let pitch = image.pitch();
        let rows = image.data_mut().chunks_mut(pitch).zip(luma.rows());
        for (y, (output, luma)) in rows.enumerate() {
            let (_, chroma_y) = self.chroma_position(0, y);
            let [u, v] = [self.u(), self.v()].map(|plane| plane.row(chroma_y));
            for (x, (pixel, &luma)) in output
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(luma)
                .enumerate()
            {
                let (chroma_x, _) = self.chroma_position(x, 0);
                let (u, v) = (usize::from(u[chroma_x]), usize::from(v[chroma_x]));
                let luma = Y[usize::from(luma)];
                *pixel = [
                    round(luma + BLUE_U[u]),
                    round(luma + GREEN_U[u] + GREEN_V[v]),
                    round(luma + RED_V[v]),
                    255,
                ];
            }
        }
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 仕様の式を、丸めずに計算した値。
    fn exact(y: usize, u: usize, v: usize) -> [f64; 3] {
        let y = (y as f64 - 16.0) / 219.0;
        let [pb, pr] = [u, v].map(|value| (value as f64 - 128.0) / 224.0);
        let (kr, kb) = (0.299, 0.114);
        let green = y
            - 2.0 * (1.0 - kb) * kb / (1.0 - kb - kr) * pb
            - 2.0 * (1.0 - kr) * kr / (1.0 - kb - kr) * pr;
        [y + 2.0 * (1.0 - kb) * pb, green, y + 2.0 * (1.0 - kr) * pr]
            .map(|value| (value * 255.0).clamp(0.0, 255.0))
    }

    #[test]
    fn 仕様の式に最も近い整数になる() {
        // 0.5に、固定小数点数の3つの値の誤差(それぞれ2の-22乗以下)を加えたもの。
        let limit = 0.5 + 3.0 * 2_f64.powi(-22) + 1e-9;
        for y in (0..256).step_by(5) {
            for u in 0..256 {
                for v in 0..256 {
                    let actual = [
                        round(Y[y] + BLUE_U[u]),
                        round(Y[y] + GREEN_U[u] + GREEN_V[v]),
                        round(Y[y] + RED_V[v]),
                    ];
                    for (actual, exact) in actual.into_iter().zip(exact(y, u, v)) {
                        let error = (f64::from(actual) - exact).abs();
                        assert!(error <= limit, "{y} {u} {v}: {actual} {exact}");
                    }
                }
            }
        }
    }
}
