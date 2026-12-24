//! 符号表(仕様の3章)。

use dxrust_core::SoundDataError;

use super::{
    TRUNCATED_SETUP,
    bits::{BitReader, ilog},
    invalid,
    try_vec,
};

const SYNC_PATTERN: u32 = 0x56_4342;
/// 表で一度に引く符号の最大の長さ。
const FAST_BITS: u32 = 9;
/// 1つのストリームの符号表が持つ値の、合計の最大の数。
///
/// 小さなファイルで、大量のメモリを使わせないためのもの。公式の符号化器が作る表は、数万にとどまる。
const MAX_TOTAL_VALUES: usize = 1 << 24;

/// 符号から、番号とベクトルを求める表。
pub(super) struct Codebook {
    dimensions: usize,
    entries: usize,
    /// 続く数ビットから求めた、番号と符号の長さ。長さが0なら`long`を探す。
    fast: Vec<(u32, u8)>,
    /// `fast`に収まらない符号。先頭のビットを最上位に寄せた値の順に並ぶ。
    long: Vec<LongCode>,
    /// 番号ごとのベクトルを並べたもの。ベクトルに対応しない表では空。
    vectors: Vec<f32>,
}

struct LongCode {
    code: u32,
    entry: u32,
    len: u8,
}

impl Codebook {
    /// 設定ヘッダーから読む。`total`には、これまでに読んだ表が持つ値の数を渡す。
    pub fn read(bits: &mut BitReader, total: &mut usize) -> Result<Self, SoundDataError> {
        let mut read = |count| bits.read(count).ok_or(TRUNCATED_SETUP);
        if read(24)? != SYNC_PATTERN {
            return Err(invalid("符号表の始まりの印がありません"));
        }
        let dimensions = read(16)? as usize;
        let entries = read(24)? as usize;
        *total = total.saturating_add(entries.saturating_mul(dimensions.max(1)));
        if *total > MAX_TOTAL_VALUES {
            return Err(SoundDataError::UnsupportedOgg {
                reason: "符号表が大きすぎます",
            });
        }

        let lengths = read_lengths(bits, entries)?;
        let codes = assign_codes(&lengths)?;
        let vectors = read_vectors(bits, entries, dimensions)?;

        let max_len = lengths.iter().copied().max().unwrap_or(0);
        let fast_bits = u32::from(max_len).min(FAST_BITS);
        let mut fast = vec![(0, 0); 1 << fast_bits];
        let mut long = Vec::new();
        for (entry, len, code) in codes {
            if u32::from(len) <= fast_bits {
                // 表は、最初のビットを最下位とする値で引く。
                let first = code.reverse_bits() as usize;
                for slot in fast.iter_mut().skip(first).step_by(1 << len) {
                    *slot = (entry, len);
                }
            } else {
                long.push(LongCode { code, entry, len });
            }
        }
        long.sort_unstable_by_key(|long| long.code);
        if let [(entry, 1), (_, 0)] = fast[..] {
            // 番号が1つだけの表では、符号のビットの値を問わない。
            fast[1] = (entry, 1);
        }
        Ok(Self {
            dimensions,
            entries,
            fast,
            long,
            vectors,
        })
    }

    pub fn dimensions(&self) -> usize {
        self.dimensions
    }

    pub fn entries(&self) -> usize {
        self.entries
    }

    pub fn has_vectors(&self) -> bool {
        !self.vectors.is_empty()
    }

    /// 符号を1つ読み、番号を返す。
    pub fn decode(&self, bits: &mut BitReader) -> Option<u32> {
        let next = bits.peek();
        let (mut entry, mut len) = self.fast[next as usize & (self.fast.len() - 1)];
        if len == 0 {
            let code = next.reverse_bits();
            let index = self.long.partition_point(|long| long.code <= code);
            // 使う番号のない表では、何も見つからない。
            let long = self.long.get(index.checked_sub(1)?)?;
            (entry, len) = (long.entry, long.len);
        }
        bits.skip(len.into())?;
        Some(entry)
    }

    /// 符号を1つ読み、ベクトルを返す。ベクトルに対応しない表では`None`になる。
    pub fn decode_vector(&self, bits: &mut BitReader) -> Option<&[f32]> {
        let start = self.decode(bits)? as usize * self.dimensions;
        self.vectors.get(start..start + self.dimensions)
    }
}

/// 番号ごとの符号の長さを読む。使わない番号の長さは0とする。
fn read_lengths(bits: &mut BitReader, entries: usize) -> Result<Vec<u8>, SoundDataError> {
    let mut read = |count| bits.read(count).ok_or(TRUNCATED_SETUP);
    let mut lengths = try_vec(entries)?;
    let is_ordered = read(1)? != 0;
    if is_ordered {
        let mut len = read(5)? + 1;
        while lengths.len() < entries {
            let rest = entries - lengths.len();
            let count = read(ilog(rest as u32))? as usize;
            if count > rest || len > 32 {
                return Err(invalid("符号の長さの並びが不正です"));
            }
            lengths.resize(lengths.len() + count, len as u8);
            len += 1;
        }
    } else {
        let is_sparse = read(1)? != 0;
        for _ in 0..entries {
            let is_used = !is_sparse || read(1)? != 0;
            lengths.push(if is_used { read(5)? as u8 + 1 } else { 0 });
        }
    }
    Ok(lengths)
}

/// 番号の順に、空いている最も小さい符号を割り当てる。番号、長さ、最上位に寄せた符号の組を返す。
fn assign_codes(lengths: &[u8]) -> Result<Vec<(u32, u8, u32)>, SoundDataError> {
    let used = lengths.iter().filter(|&&len| len > 0).count();
    let mut codes = try_vec(used)?;
    // 割り当てていない部分木の、最も小さい符号。符号は左から詰めるため、深さごとに1つまでしか残らず、
    // 深いものほど左にある。
    let mut free = [None; 33];
    free[0] = Some(0_u32);
    for (entry, &len) in lengths.iter().enumerate().filter(|(_, len)| **len > 0) {
        let depth = usize::from(len);
        let from = (0..=depth)
            .rev()
            .find(|&depth| free[depth].is_some())
            .ok_or(invalid("符号の数が、長さから決まる上限を超えています"))?;
        let code = free[from].take().unwrap_or_default();
        for (depth, free) in free.iter_mut().enumerate().take(depth + 1).skip(from + 1) {
            *free = Some(code | 1 << (32 - depth));
        }
        codes.push((entry as u32, len, code));
    }
    let is_single = matches!(codes[..], [(_, 1, _)]);
    if used > 0 && !is_single && free.iter().any(Option::is_some) {
        return Err(invalid("どの番号にも対応しない符号があります"));
    }
    Ok(codes)
}

/// 番号ごとのベクトルを読んで並べる。
fn read_vectors(
    bits: &mut BitReader,
    entries: usize,
    dimensions: usize,
) -> Result<Vec<f32>, SoundDataError> {
    let mut read = |count| bits.read(count).ok_or(TRUNCATED_SETUP);
    let lookup_type = read(4)?;
    if lookup_type == 0 {
        return Ok(Vec::new());
    }
    if lookup_type > 2 {
        return Err(invalid("符号表のベクトルの種類が不正です"));
    }
    let minimum = unpack_float(read(32)?);
    let delta = unpack_float(read(32)?);
    let value_bits = read(4)? + 1;
    let is_sequence = read(1)? != 0;
    if entries == 0 || dimensions == 0 {
        return Err(invalid("符号表のベクトルが空です"));
    }
    let count = if lookup_type == 1 {
        lookup1_values(entries, dimensions)
    } else {
        entries * dimensions
    };
    let mut multiplicands = try_vec(count)?;
    for _ in 0..count {
        multiplicands.push(read(value_bits)? as f32);
    }

    let mut vectors = try_vec(entries * dimensions)?;
    for entry in 0..entries {
        let mut last = 0.0;
        let mut rest = entry;
        for dimension in 0..dimensions {
            let index = if lookup_type == 1 {
                let index = rest % count;
                rest /= count;
                index
            } else {
                entry * dimensions + dimension
            };
            let value = multiplicands[index] * delta + minimum + last;
            if is_sequence {
                last = value;
            }
            vectors.push(value);
        }
    }
    Ok(vectors)
}

/// `dimensions`乗しても`entries`を超えない、最大の整数。
fn lookup1_values(entries: usize, dimensions: usize) -> usize {
    let fits = |value: usize| {
        u32::try_from(dimensions)
            .ok()
            .and_then(|dimensions| value.checked_pow(dimensions))
            .is_some_and(|power| power <= entries)
    };
    // 浮動小数点数で見積もった値は、1つずれることがあるため、確実に小さい値から数える。
    let mut value = ((entries as f64).powf(1.0 / dimensions as f64) as usize).saturating_sub(1);
    while fits(value + 1) {
        value += 1;
    }
    value
}

/// 仕様の`float32_unpack`。IEEE 754とは異なる形式で、符号、指数、仮数の順に並ぶ。
fn unpack_float(value: u32) -> f32 {
    let mantissa = f64::from(value & 0x1F_FFFF);
    let exponent = (value >> 21 & 0x3FF) as i32 - 788;
    let magnitude = mantissa * 2_f64.powi(exponent);
    let value = if value >> 31 != 0 {
        -magnitude
    } else {
        magnitude
    };
    value as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 仕様の例のとおりに符号を割り当てる() {
        let codes = assign_codes(&[2, 4, 4, 4, 4, 2, 3, 3]).unwrap();
        let codes: Vec<_> = codes
            .into_iter()
            .map(|(_, len, code)| format!("{:0len$b}", code >> (32 - len), len = len.into()))
            .collect();
        assert_eq!(
            codes,
            ["00", "0100", "0101", "0110", "0111", "10", "110", "111"]
        );
    }

    #[test]
    fn 過不足のある木を拒否する() {
        for lengths in [&[1, 1, 1][..], &[1, 2], &[2], &[0, 32], &[1, 2, 2, 32]] {
            assert!(assign_codes(lengths).is_err(), "{lengths:?}");
        }
        for lengths in [&[1, 1][..], &[1], &[0, 1, 0], &[0, 0], &[]] {
            assert!(assign_codes(lengths).is_ok(), "{lengths:?}");
        }
        // 長さ32の符号まで、すべて埋まる木。
        let lengths: Vec<u8> = (1..=32).chain([32]).collect();
        let codes = assign_codes(&lengths).unwrap();
        assert_eq!(codes[31..], [(31, 32, u32::MAX - 1), (32, 32, u32::MAX)]);
    }

    /// 値と、そのビット数を順に並べたバイト列。
    fn pack(values: &[(u32, u32)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let bits = values
            .iter()
            .flat_map(|&(value, count)| (0..count).map(move |bit| value >> bit & 1));
        for (index, bit) in bits.enumerate() {
            if index % 8 == 0 {
                bytes.push(0);
            }
            *bytes.last_mut().unwrap() |= (bit << (index % 8)) as u8;
        }
        bytes
    }

    #[test]
    fn 長さの順に並べた形式を読む() {
        let read = |entries, values: &[(u32, u32)]| {
            let bytes = pack(&[&[(1, 1)], values].concat());
            read_lengths(&mut BitReader::new(&bytes), entries)
        };
        // 長さ3が1つ、長さ4が0個、長さ5が4つ。数のビット数は、残りの数で決まる。
        let values = [(2, 5), (1, 3), (0, 3), (4, 3)];
        assert_eq!(read(5, &values).unwrap(), [3, 5, 5, 5, 5]);
        // 残りより多い。
        assert!(read(5, &[(2, 5), (6, 3)]).is_err());
        // 長さは32まで。
        assert_eq!(read(1, &[(31, 5), (1, 1)]).unwrap(), [32]);
        assert!(read(1, &[(31, 5), (0, 1), (1, 1)]).is_err());
    }

    #[test]
    fn 値の合計の数を制限する() {
        let book = |dimensions| {
            let lengths = [(1, 1), (8, 5), (512, 10)];
            let header = [(SYNC_PATTERN, 24), (dimensions, 16), (512, 24)];
            pack(&[&header[..], &lengths, &[(0, 4), (0, 32)]].concat())
        };
        let read = |dimensions, total: &mut usize| {
            Codebook::read(&mut BitReader::new(&book(dimensions)), total).map(|_| ())
        };
        let mut total = 0;
        assert_eq!(read(32767, &mut total), Ok(()));
        // 512個で、ちょうど上限になる。
        assert_eq!(read(1, &mut total), Ok(()));
        // 次元が0でも、番号の数は数える。
        assert!(matches!(
            read(0, &mut total),
            Err(SoundDataError::UnsupportedOgg { .. })
        ));
    }

    #[test]
    fn 格子の辺の数を求める() {
        for (entries, dimensions, expected) in [
            (1, 1, 1),
            (1, 65535, 1),
            (81, 4, 3),
            (80, 4, 2),
            (125, 3, 5),
            (124, 3, 4),
            ((1 << 24) - 1, 1, (1 << 24) - 1),
            ((1 << 24) - 1, 2, 4095),
        ] {
            assert_eq!(lookup1_values(entries, dimensions), expected);
        }
    }

    #[test]
    fn 浮動小数点数を展開する() {
        for (packed, expected) in [
            (0, 0.0),
            (788 << 21 | 1, 1.0),
            (1 << 31 | 788 << 21 | 3, -3.0),
            (786 << 21 | 5, 1.25),
            (788 << 21 | 0x1F_FFFF, 2_097_151.0),
            (1023 << 21 | 1, f32::INFINITY),
        ] {
            assert_eq!(unpack_float(packed), expected, "{packed:#X}");
        }
    }
}
