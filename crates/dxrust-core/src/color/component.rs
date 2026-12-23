use super::ColorU8;

/// 1画素の1成分です。形式の変換は、すべてこの値を経由します。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Component {
    /// `width`ビットの符号なし整数。全ビットが1の値が最大の明るさになる。
    Unorm {
        value: u32,
        width: u32,
    },
    Float(f32),
}

/// `width`ビットで表せる最大の値。
pub(crate) const fn max_of(width: u32) -> u32 {
    if width == 0 {
        0
    } else {
        u32::MAX >> (32 - width)
    }
}

/// 整数の成分のビット幅を変えます。
///
/// 狭めるときは下位を切り捨て、広げるときは最大値が最大値になるように拡大して、端数を切り捨てる。
/// 拡大は、`GetColor5`の`値 * 255 / 最大値`と、`GraphColorMatchBltVer2`の
/// `(値 << 差) + 値 * (2^差 - 1) / 最大値`のどちらとも等しい。
pub(crate) fn rescale(value: u32, from: u32, to: u32) -> u32 {
    if to == 0 {
        0
    } else if from >= to {
        value >> (from - to)
    } else {
        let scaled = u64::from(value) * u64::from(max_of(to)) / u64::from(max_of(from));
        // valueがfromビットに収まるので、結果はtoビットに収まる。
        scaled as u32
    }
}

impl Component {
    /// 形式にない成分の代わりに使う、最大の明るさ。どの幅にしても最大値になる。
    pub const MAX: Self = Self::Unorm { value: 1, width: 1 };

    pub const fn from_u8(value: u8) -> Self {
        Self::Unorm {
            value: value as u32,
            width: 8,
        }
    }

    pub fn from_color(color: ColorU8) -> [Self; 4] {
        color.to_rgba().map(Self::from_u8)
    }

    /// `width`ビットの整数にする前の、整数の値とビット幅。
    ///
    /// 8ビット以下にするときは、いったん8ビットに切り捨てる。
    /// 原典は、小数と1成分が16ビットの形式でこの計算をする。
    pub fn quantize(self, width: u32) -> (u32, u32) {
        match self {
            Self::Unorm { value, width: from } if from > 8 && width <= 8 => {
                (value >> (from - 8), 8)
            }
            Self::Unorm { value, width: from } => (value, from),
            // NaNは、`as`によって0になる。
            Self::Float(value) if width <= 8 => ((value.clamp(0.0, 1.0) * 255.0) as u32, 8),
            Self::Float(value) => ((value.clamp(0.0, 1.0) * 65535.0) as u32, 16),
        }
    }

    pub fn to_unorm(self, width: u32) -> u32 {
        let (value, from) = self.quantize(width);
        rescale(value, from, width)
    }

    pub fn to_u8(self) -> u8 {
        self.to_unorm(8) as u8
    }

    pub fn to_f32(self) -> f32 {
        match self {
            Self::Unorm { value, width } => value as f32 / max_of(width) as f32,
            Self::Float(value) => value,
        }
    }

    /// 8ビットの色の成分`key`と同じ色かを返します。粗いほうの精度で比べる。
    pub fn matches(self, key: u8) -> bool {
        match self {
            Self::Unorm { value, width } if width <= 8 => value == rescale(key.into(), 8, width),
            _ => self.to_u8() == key,
        }
    }
}

pub(crate) fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits & 0x8000) << 16;
    let exponent = u32::from(bits >> 10) & 0x1f;
    let fraction = u32::from(bits & 0x3ff);
    match exponent {
        0 => {
            // 非正規化数の単位は2の-24乗。
            let magnitude = fraction as f32 / 16_777_216.0;
            f32::from_bits(sign | magnitude.to_bits())
        }
        31 => f32::from_bits(sign | 0x7f80_0000 | (fraction << 13)),
        _ => f32::from_bits(sign | ((exponent + 112) << 23) | (fraction << 13)),
    }
}

/// 0に近いほうへ丸める。範囲を超える有限の値は、表せる最大の値にする。
pub(crate) fn f32_to_f16(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = (bits >> 16) & 0x8000;
    let exponent = (bits >> 23) & 0xff;
    let fraction = bits & 0x7f_ffff;
    let magnitude = match exponent {
        255 if fraction == 0 => 0x7c00,
        255 => 0x7e00 | (fraction >> 13),
        143.. => 0x7bff,
        113.. => ((exponent - 112) << 10) | (fraction >> 13),
        103.. => (fraction | 0x80_0000) >> (126 - exponent),
        _ => 0,
    };
    (sign | magnitude) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 拡大は原典の2つの式と一致する() {
        for from in 1..=8 {
            for to in from + 1..=8 {
                for value in 0..=max_of(from) {
                    let shift = to - from;
                    let general = (value << shift) + value * ((1 << shift) - 1) / max_of(from);
                    assert_eq!(rescale(value, from, to), general, "{value} {from} {to}");
                }
            }
            for value in 0..=max_of(from) {
                assert_eq!(rescale(value, from, 8), value * 255 / max_of(from));
            }
        }
    }

    #[test]
    fn 縮小は下位を切り捨てる() {
        assert_eq!(rescale(0xff, 8, 5), 0x1f);
        assert_eq!(rescale(0x87, 8, 5), 0x10);
        assert_eq!(rescale(0x7f, 8, 1), 0);
        assert_eq!(rescale(0x80, 8, 1), 1);
        assert_eq!(rescale(u32::MAX, 32, 1), 1);
        assert_eq!(rescale(0xff, 8, 0), 0);
    }

    #[test]
    fn 幅の両端であふれない() {
        assert_eq!(rescale(1, 1, 32), u32::MAX);
        assert_eq!(rescale(0x7fff_ffff, 31, 32), u32::MAX);
        assert_eq!(rescale(u32::MAX, 32, 32), u32::MAX);
        assert_eq!((max_of(0), max_of(1), max_of(32)), (0, 1, u32::MAX));
    }

    #[test]
    fn 小数は範囲に収めて切り捨てる() {
        let unorm = |value, width| Component::Float(value).to_unorm(width);
        assert_eq!(unorm(0.5, 8), 127);
        assert_eq!(unorm(1.0, 8), 255);
        assert_eq!(unorm(7.5, 8), 255);
        assert_eq!(unorm(-1.0, 8), 0);
        assert_eq!(unorm(f32::NAN, 8), 0);
        assert_eq!(unorm(f32::INFINITY, 8), 255);
        assert_eq!(unorm(0.5, 16), 32767);
        assert_eq!(unorm(2.0, 16), 65535);
        // 127 >> 3
        assert_eq!(unorm(0.5, 5), 15);
        // 32767 >> 6
        assert_eq!(unorm(0.5, 10), 511);
    }

    /// IEEE 754のbinary16の代表的な値。
    #[test]
    fn 半精度を単精度にする() {
        for (bits, value) in [
            (0x0000, 0.0),
            (0x3c00, 1.0),
            (0xc000, -2.0),
            (0x3555, 0.333_251_95),
            (0x7bff, 65504.0),
            (0x0400, 2f32.powi(-14)),
            (0x0001, 2f32.powi(-24)),
            (0x03ff, 1023.0 * 2f32.powi(-24)),
            (0x8001, -(2f32.powi(-24))),
            (0x7c00, f32::INFINITY),
            (0xfc00, f32::NEG_INFINITY),
        ] {
            assert_eq!(f16_to_f32(bits), value, "{bits:#06x}");
        }
        assert_eq!(f16_to_f32(0x8000).to_bits(), 0x8000_0000);
        assert!(f16_to_f32(0x7e00).is_nan());
    }

    #[test]
    fn 単精度を半精度に切り捨てる() {
        for (value, bits) in [
            (0.0, 0x0000),
            (-0.0, 0x8000),
            (1.0, 0x3c00),
            (0.1, 0x2e66),
            (-0.1, 0xae66),
            (1.0 / 3.0, 0x3555),
            // 0.3 = 1.2 * 2^-2で、0.2 * 1024 = 204.8。0.7 = 1.4 * 2^-1で、0.4 * 1024 = 409.6。
            (0.3, (13 << 10) | 204),
            (-0.3, 0x8000 | (13 << 10) | 204),
            (0.7, (14 << 10) | 409),
            (65504.0, 0x7bff),
            (65536.0, 0x7bff),
            (-1e9, 0xfbff),
            (2f32.powi(-14), 0x0400),
            (2f32.powi(-15), 0x0200),
            (2f32.powi(-24), 0x0001),
            (2f32.powi(-25), 0x0000),
            (1.99 * 2f32.powi(-24), 0x0001),
            (f32::INFINITY, 0x7c00),
            (f32::NEG_INFINITY, 0xfc00),
        ] {
            assert_eq!(f32_to_f16(value), bits, "{value}");
        }
        // 下位のビットだけが1の非数も、無限大にしない。
        for nan in [f32::NAN, f32::from_bits(0x7f80_0001)] {
            assert!(f16_to_f32(f32_to_f16(nan)).is_nan());
        }
    }

    #[test]
    fn 半精度の全ての値が往復で変わらない() {
        for bits in 0..=u16::MAX {
            let value = f16_to_f32(bits);
            if !value.is_nan() {
                assert_eq!(f32_to_f16(value), bits);
            }
        }
    }
}
