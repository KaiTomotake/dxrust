use std::io;

use super::{ArchiveError, new_vec};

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
