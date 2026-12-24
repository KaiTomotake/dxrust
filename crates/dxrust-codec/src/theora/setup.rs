//! 設定ヘッダー(仕様の6.4節)。

use super::{TheoraError, bits::BitReader, header::setup_body, invalid};

/// 復号の設定。
pub(super) struct Setup {
    /// 量子化の番号ごとの、ループフィルターの強さ。
    pub loop_filter_limits: [u8; 64],
    quant: Quant,
    /// 係数の位置による5つの組に、16個ずつ。
    pub huffman: Vec<HuffmanTree>,
}

/// 係数の位置による組の数と、1つの組にある表の数。
const HUFFMAN_GROUPS: usize = 5;
pub(super) const HUFFMAN_GROUP_SIZE: usize = 16;

impl Setup {
    pub fn read(packet: &[u8]) -> Result<Self, TheoraError> {
        let bits = &mut BitReader::new(setup_body(packet)?);
        let count = bits.read(3);
        let loop_filter_limits = std::array::from_fn(|_| bits.read(count) as u8);
        let quant = Quant::read(bits)?;
        let mut huffman = Vec::with_capacity(HUFFMAN_GROUPS * HUFFMAN_GROUP_SIZE);
        for _ in 0..HUFFMAN_GROUPS * HUFFMAN_GROUP_SIZE {
            huffman.push(HuffmanTree::read(bits)?);
        }
        Ok(Self {
            loop_filter_limits,
            quant,
            huffman,
        })
    }

    /// 逆量子化の行列を、自然な順で作る(仕様の6.4.3節)。
    pub fn quant_matrix(&self, is_intra: bool, plane: usize, quant_index: u8) -> [u16; 64] {
        self.quant.matrix(is_intra, plane, quant_index)
    }
}

const TRUNCATED: TheoraError = invalid("設定ヘッダーが途中で終わっています");

struct Quant {
    ac_scale: [u16; 64],
    dc_scale: [u16; 64],
    base_matrices: Vec<[u8; 64]>,
    /// イントラとインターのそれぞれに、3つの面の分。
    ranges: [[Vec<QuantRange>; 3]; 2],
}

/// 量子化の番号の範囲。両端の行列から、間の行列を補間する。
#[derive(Clone)]
struct QuantRange {
    start: u32,
    size: u32,
    /// 両端の`base_matrices`の番号。
    matrices: [usize; 2],
}

impl Quant {
    fn read(bits: &mut BitReader) -> Result<Self, TheoraError> {
        let mut read_scale = || {
            let count = bits.read(4) + 1;
            std::array::from_fn(|_| bits.read(count) as u16)
        };
        let ac_scale = read_scale();
        let dc_scale = read_scale();
        let matrix_count = bits.read(9) + 1;
        if matrix_count > 384 {
            return Err(invalid("量子化の行列が多すぎます"));
        }
        let base_matrices: Vec<[u8; 64]> = (0..matrix_count)
            .map(|_| std::array::from_fn(|_| bits.read(8) as u8))
            .collect();
        if bits.is_past_end() {
            return Err(TRUNCATED);
        }

        let mut ranges: [[Vec<QuantRange>; 3]; 2] = Default::default();
        for kind in 0..2 {
            for plane in 0..3 {
                let is_new = (kind, plane) == (0, 0) || bits.read_flag();
                ranges[kind][plane] = if is_new {
                    read_ranges(bits, matrix_count)?
                } else if kind > 0 && bits.read_flag() {
                    ranges[kind - 1][plane].clone()
                } else {
                    // 直前に読んだもの。
                    let previous = kind * 3 + plane - 1;
                    ranges[previous / 3][previous % 3].clone()
                };
            }
        }
        Ok(Self {
            ac_scale,
            dc_scale,
            base_matrices,
            ranges,
        })
    }

    fn matrix(&self, is_intra: bool, plane: usize, quant_index: u8) -> [u16; 64] {
        let ranges = &self.ranges[usize::from(!is_intra)][plane];
        let quant_index = usize::from(quant_index);
        let position = quant_index as u32;
        // 範囲は0から63までをすき間なく覆う。
        let range = ranges
            .iter()
            .rfind(|range| range.start <= position)
            .unwrap_or(&ranges[0]);
        let [first, last] = range.matrices.map(|index| &self.base_matrices[index]);
        let last_weight = position - range.start;
        let first_weight = range.size - last_weight;
        std::array::from_fn(|index| {
            let base = (2 * first_weight * u32::from(first[index])
                + 2 * last_weight * u32::from(last[index])
                + range.size)
                / (2 * range.size);
            let (scale, minimum) = if index == 0 {
                (self.dc_scale[quant_index], 16)
            } else {
                (self.ac_scale[quant_index], 8)
            };
            let minimum = if is_intra { minimum } else { minimum * 2 };
            (u32::from(scale) * base / 100 * 4).clamp(minimum, 4096) as u16
        })
    }
}

fn read_ranges(bits: &mut BitReader, matrix_count: u32) -> Result<Vec<QuantRange>, TheoraError> {
    let index_bits = bit_width(matrix_count - 1);
    let read_index = |bits: &mut BitReader| {
        let index = bits.read(index_bits);
        if index >= matrix_count {
            return Err(invalid("量子化の行列の番号が不正です"));
        }
        Ok(index as usize)
    };
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut first = read_index(bits)?;
    while start < 63 {
        let size = bits.read(bit_width(62 - start)) + 1;
        let last = read_index(bits)?;
        ranges.push(QuantRange {
            start,
            size,
            matrices: [first, last],
        });
        start += size;
        first = last;
    }
    if start > 63 {
        return Err(invalid("量子化の番号の範囲が63を超えます"));
    }
    Ok(ranges)
}

/// 値を表すのに必要なビットの数。
fn bit_width(value: u32) -> u32 {
    u32::BITS - value.leading_zeros()
}

/// 係数の種類を表す、ハフマン符号の木。
pub(super) struct HuffmanTree {
    root: Node,
    /// 枝分かれする節の、0と1の先。
    branches: Vec<[Node; 2]>,
}

#[derive(Clone, Copy)]
enum Node {
    Branch(u8),
    Leaf(u8),
}

impl HuffmanTree {
    /// 仕様で決められた、葉の数の上限。符号の長さの上限の32ビットは、葉の数を守れば超えない。
    const MAX_LEAVES: usize = 32;

    fn read(bits: &mut BitReader) -> Result<Self, TheoraError> {
        let mut branches = Vec::new();
        let root = Self::read_node(bits, &mut branches)?;
        if bits.is_past_end() {
            return Err(TRUNCATED);
        }
        Ok(Self { root, branches })
    }

    fn read_node(bits: &mut BitReader, branches: &mut Vec<[Node; 2]>) -> Result<Node, TheoraError> {
        if bits.read_flag() {
            return Ok(Node::Leaf(bits.read(5) as u8));
        }
        // 葉の数は、枝分かれする節の数より1つ多い。
        if branches.len() + 1 == Self::MAX_LEAVES {
            return Err(if bits.is_past_end() {
                TRUNCATED
            } else {
                invalid("ハフマン符号の表が大きすぎます")
            });
        }
        let index = branches.len();
        branches.push([Node::Leaf(0); 2]);
        for side in 0..2 {
            branches[index][side] = Self::read_node(bits, branches)?;
        }
        Ok(Node::Branch(index as u8))
    }

    /// 符号を1つ読み、係数の種類を返す。
    pub fn read_token(&self, bits: &mut BitReader) -> u8 {
        let mut node = self.root;
        loop {
            match node {
                Node::Leaf(token) => return token,
                Node::Branch(index) => {
                    node = self.branches[usize::from(index)][bits.read(1) as usize];
                }
            }
        }
    }
}
