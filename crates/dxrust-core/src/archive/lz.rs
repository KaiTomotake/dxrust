use std::io;

use super::{ArchiveError, new_vec};
use crate::Error;

const TRUNCATED: ArchiveError = ArchiveError::Corrupted {
    reason: "LZ圧縮のデータが途中で終わっています",
};
const INVALID_REFERENCE: ArchiveError = ArchiveError::Corrupted {
    reason: "LZ圧縮のデータの参照先が不正です",
};
const INVALID_SIZE: ArchiveError = ArchiveError::Corrupted {
    reason: "LZ圧縮の展開後の大きさが一致しません",
};
/// 展開後の大きさ、圧縮後の大きさ、キーコード。
const HEADER_SIZE: usize = 9;
/// これより短い一致は、圧縮されない。
const MIN_LENGTH: usize = 4;
/// 1つの一致の最大の長さ。この長さの一致は、4バイト以上で表される。
const MAX_LENGTH: u64 = 0x1fff + MIN_LENGTH as u64;
/// これより離れた内容は、参照できない。
const MAX_DISTANCE: usize = (1 << 24) - 1;
/// 一致を探すときに、比べる位置の数の上限。多いほど小さくなるが、遅くなる。
const MAX_SEARCH: usize = 64;
/// 4バイトの内容から、最後に現れた位置を引く表の大きさ。
const TABLE_BITS: u32 = 16;
/// 位置がないことを表す値。
const NONE: u32 = u32::MAX;

/// DXアーカイブと同じLZ圧縮のデータを展開します。`DXA_Decode`に当たります。
///
/// 圧縮されたデータの後に、ほかのデータが続いていても構いません。
///
/// # Errors
///
/// - データが壊れているとき: [`ArchiveError::Corrupted`]を包んだエラー
/// - メモリが足りないとき: [`io::ErrorKind::OutOfMemory`]
pub fn dxa_decode(data: &[u8]) -> io::Result<Vec<u8>> {
    let size = data.first_chunk().ok_or(TRUNCATED)?;
    decode(data, u32::from_le_bytes(*size).into())
}

/// DXアーカイブと同じ形式でLZ圧縮します。`DXA_Encode`に当たります。
///
/// 一致の探し方が違うため、`DXA_Encode`の結果とは異なることがあります。展開すると、どちらも同じ内容になります。
///
/// # Errors
///
/// 圧縮前か圧縮後の大きさが32ビットで表せないとき、[`Error::InvalidArgument`]を返します。
pub fn dxa_encode(data: &[u8]) -> Result<Vec<u8>, Error> {
    const TOO_LARGE: Error = Error::invalid_argument("data", "4GiB以上のデータは圧縮できません");
    let size = u32::try_from(data.len()).map_err(|_| TOO_LARGE)?;

    // 最も少ない値をキーコードにする。
    let mut counts = [0_u32; 256];
    for &byte in data {
        counts[usize::from(byte)] += 1;
    }
    let key_code = (0..=u8::MAX)
        .min_by_key(|&byte| counts[usize::from(byte)])
        .unwrap_or_default();

    let mut output = Vec::with_capacity(HEADER_SIZE + data.len() / 2);
    output.extend(size.to_le_bytes());
    output.extend([0; 4]);
    output.push(key_code);

    let mut matcher = Matcher::new(data);
    let mut position = 0;
    while let Some(&byte) = data.get(position) {
        let Some(Match { length, distance }) = matcher.find(position) else {
            output.push(byte);
            if byte == key_code {
                output.push(byte);
            }
            matcher.insert(position);
            position += 1;
            continue;
        };
        let length_code = length - MIN_LENGTH;
        // 距離の0は、1つ前を表す。
        let [d0, d1, d2, _] = (distance as u32 - 1).to_le_bytes();
        let distance_size = distance_size(distance);
        let control =
            (length_code & 0x1f) << 3 | usize::from(length_code > 0x1f) << 2 | (distance_size - 1);
        let control = control as u8;
        output.extend([key_code, control + u8::from(control >= key_code)]);
        if length_code > 0x1f {
            output.push((length_code >> 5) as u8);
        }
        output.extend(&[d0, d1, d2][..distance_size]);
        for position in position..position + length {
            matcher.insert(position);
        }
        position += length;
    }

    let end = u32::try_from(output.len()).map_err(|_| TOO_LARGE)?;
    output[4..8].copy_from_slice(&end.to_le_bytes());
    Ok(output)
}

/// 距離を表すバイト数。
fn distance_size(distance: usize) -> usize {
    match distance - 1 {
        0..=0xff => 1,
        0x100..=0xffff => 2,
        _ => 3,
    }
}

struct Match {
    length: usize,
    distance: usize,
}

/// 前にある同じ内容を探す。
struct Matcher<'a> {
    data: &'a [u8],
    /// 4バイトの内容の、最後に現れた位置。
    last: Vec<u32>,
    /// 位置ごとの、同じ内容かもしれない前の位置。
    previous: Vec<u32>,
}

impl<'a> Matcher<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            last: vec![NONE; 1 << TABLE_BITS],
            previous: vec![NONE; data.len()],
        }
    }

    fn slot(&self, position: usize) -> Option<usize> {
        let bytes = self.data[position..].first_chunk::<MIN_LENGTH>()?;
        let hash = u32::from_le_bytes(*bytes).wrapping_mul(0x9e37_79b1);
        Some((hash >> (u32::BITS - TABLE_BITS)) as usize)
    }

    fn insert(&mut self, position: usize) {
        if let Some(slot) = self.slot(position) {
            self.previous[position] = self.last[slot];
            self.last[slot] = position as u32;
        }
    }

    /// 圧縮すると最も短くなる一致を探す。短くならなければ`None`。
    fn find(&self, position: usize) -> Option<Match> {
        let rest = &self.data[position..];
        let rest = &rest[..rest.len().min(MAX_LENGTH as usize)];
        let mut best = None;
        let mut best_gain = 0;
        let mut candidate = self.last[self.slot(position)?];
        for _ in 0..MAX_SEARCH {
            let start = candidate as usize;
            if candidate == NONE || position - start > MAX_DISTANCE {
                break;
            }
            let distance = position - start;
            // 比べる範囲が重なってもよい。
            let length = rest
                .iter()
                .zip(&self.data[start..])
                .take_while(|(a, b)| a == b)
                .count();
            if length >= MIN_LENGTH {
                let long = usize::from(length - MIN_LENGTH > 0x1f);
                let gain = length.saturating_sub(2 + long + distance_size(distance));
                if gain > best_gain {
                    best_gain = gain;
                    best = Some(Match { length, distance });
                }
            }
            if length == rest.len() {
                break;
            }
            candidate = self.previous[start];
        }
        best
    }
}

/// LZ圧縮されたデータを展開する。`expected_size`は、展開後の大きさ。
pub(super) fn decode(data: &[u8], expected_size: u64) -> io::Result<Vec<u8>> {
    let &[a, b, c, d, e, f, g, h, key_code] = data.first_chunk::<HEADER_SIZE>().ok_or(TRUNCATED)?;
    let size = u32::from_le_bytes([a, b, c, d]);
    let end = usize::try_from(u32::from_le_bytes([e, f, g, h])).map_err(|_| TRUNCATED)?;
    let codes = data.get(HEADER_SIZE..end).ok_or(TRUNCATED)?;
    let max_size = (codes.len() as u64).div_ceil(4) * MAX_LENGTH;
    if u64::from(size) != expected_size || expected_size > max_size {
        return Err(INVALID_SIZE.into());
    }

    let mut output = new_vec(expected_size)?;
    let size = size as usize;
    let mut codes = codes.iter().copied();
    while let Some(byte) = codes.next() {
        let mut next = || codes.next().ok_or(TRUNCATED);
        let control = if byte == key_code { next()? } else { key_code };
        // キーコード以外の値と、2つ続くキーコードは、その値自体を表す。
        if control == key_code {
            if output.len() == size {
                return Err(INVALID_SIZE.into());
            }
            output.push(byte);
            continue;
        }

        // キーコードと区別するため、それより大きい値には1が足されている。
        let control = control - u8::from(control > key_code);
        let mut length = usize::from(control >> 3);
        if control & 0b100 != 0 {
            length |= usize::from(next()?) << 5;
        }
        length += MIN_LENGTH;
        let distance = match control & 0b11 {
            0 => u32::from_le_bytes([next()?, 0, 0, 0]),
            1 => u32::from_le_bytes([next()?, next()?, 0, 0]),
            2 => u32::from_le_bytes([next()?, next()?, next()?, 0]),
            _ => return Err(INVALID_REFERENCE.into()),
        } as usize
            + 1;

        let start = output.len().checked_sub(distance);
        let start = start.ok_or(INVALID_REFERENCE)?;
        if length > size - output.len() {
            return Err(INVALID_SIZE.into());
        }
        // 距離より長い一致は、同じ内容を繰り返す。
        while length > 0 {
            let count = length.min(output.len() - start);
            output.extend_from_within(start..start + count);
            length -= count;
        }
    }
    if output.len() != size {
        return Err(INVALID_SIZE.into());
    }
    Ok(output)
}
