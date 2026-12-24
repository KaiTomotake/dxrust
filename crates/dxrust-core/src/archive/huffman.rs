use std::{cmp::Reverse, collections::BinaryHeap, io};

use super::{ArchiveError, new_vec};

const TRUNCATED: ArchiveError = ArchiveError::Corrupted {
    reason: "ハフマン圧縮のデータが途中で終わっています",
};
/// 値の種類。木の節の番号は、葉の後に続く。
const LEAVES: usize = 256;

/// ハフマン圧縮されたデータを展開する。
pub(super) fn decode(data: &[u8]) -> io::Result<Vec<u8>> {
    let mut header = BitReader { data, position: 0 };
    let size = header.read_sized()?;
    // 圧縮後の大きさ。データの長さから分かるため、使わない。
    header.read_sized()?;
    let children = children(&header.read_weights()?);
    let body = &data[header.position.div_ceil(8)..];

    // どの値も1ビット以上で表されるため、これより長くなることはない。
    if size.div_ceil(8) > body.len() as u64 {
        return Err(TRUNCATED.into());
    }
    let mut output = new_vec(size)?;
    let mut bits = body
        .iter()
        .flat_map(|byte| (0..8).map(move |bit| usize::from(byte >> bit & 1)));
    for _ in 0..size {
        let mut node = LEAVES + children.len() - 1;
        while node >= LEAVES {
            node = children[node - LEAVES][bits.next().ok_or(TRUNCATED)?];
        }
        output.push(node as u8);
    }
    Ok(output)
}

/// 出現頻度から木を作り、節ごとの2つの子の番号を返す。最後の節が根になる。
fn children(weights: &[u16; LEAVES]) -> [[usize; 2]; LEAVES - 1] {
    // 頻度が同じなら、番号の小さいものを先に選ぶ。
    let mut nodes: BinaryHeap<_> = weights
        .iter()
        .enumerate()
        .map(|(index, &weight)| Reverse((u32::from(weight), index)))
        .collect();
    let mut children = [[0; 2]; LEAVES - 1];
    for (index, children) in children.iter_mut().enumerate() {
        let mut total = 0;
        for child in children {
            // 節を1つ作るごとに1つ減るため、必ず2つ以上ある。
            if let Some(Reverse((weight, node))) = nodes.pop() {
                total += weight;
                *child = node;
            }
        }
        nodes.push(Reverse((total, LEAVES + index)));
    }
    children
}

/// 上位のビットから順に読む。
struct BitReader<'a> {
    data: &'a [u8],
    /// ビット単位の位置。
    position: usize,
}

impl BitReader<'_> {
    fn read(&mut self, count: u64) -> Result<u64, ArchiveError> {
        let mut value = 0;
        for _ in 0..count {
            let byte = self.data.get(self.position / 8).ok_or(TRUNCATED)?;
            value = value << 1 | u64::from(byte >> (7 - self.position % 8) & 1);
            self.position += 1;
        }
        Ok(value)
    }

    /// 6ビットのビット数と、そのビット数の値を読む。
    fn read_sized(&mut self) -> Result<u64, ArchiveError> {
        let count = self.read(6)? + 1;
        self.read(count)
    }

    /// 直前の値との差で記録された、値ごとの出現頻度を読む。
    fn read_weights(&mut self) -> Result<[u16; LEAVES], ArchiveError> {
        let mut weights = [0; LEAVES];
        let mut previous = 0_u16;
        for weight in &mut weights {
            let count = (self.read(3)? + 1) * 2;
            let is_negative = self.read(1)? == 1;
            let difference = self.read(count)? as u16;
            previous = if is_negative {
                previous.wrapping_sub(difference)
            } else {
                previous.wrapping_add(difference)
            };
            *weight = previous;
        }
        Ok(weights)
    }
}
