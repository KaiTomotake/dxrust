//! 1つのフレームのパケットから、ブロックごとの情報を読む(仕様の7.1節から7.7節)。

use super::{
    TheoraError,
    bits::BitReader,
    header::FrameHeader,
    layout::Layout,
    reserved,
    setup::{HUFFMAN_GROUP_SIZE, HuffmanTree, Setup},
    try_vec,
};

/// 予測に使う画像。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reference {
    /// 予測しない。
    None,
    /// 直前のフレーム。
    Previous,
    /// 直前のキーフレーム。
    Golden,
}

/// 動きベクトル。輝度の面での、画素の半分を単位とする。
pub(super) type MotionVector = [i8; 2];

#[derive(Debug, Clone, Copy)]
pub(super) struct Block {
    /// データがあるか。なければ、前のフレームと同じ内容になる。
    pub is_coded: bool,
    pub reference: Reference,
    pub motion: MotionVector,
    /// `FrameHeader::quant_indices`の中の番号。直流成分には使わない。
    pub quant: u8,
    /// 量子化された直流成分。
    pub dc: i16,
    /// 係数の数。仕様の数え方による。
    pub coefficient_count: u8,
    /// 次に読む係数の位置。
    next_index: u8,
    /// `FrameBlocks::coefficients`での番号。0でない交流成分がなければ`NO_COEFFICIENTS`。
    coefficients: u32,
}

const NO_COEFFICIENTS: u32 = u32::MAX;

impl Block {
    const UNCODED: Self = Self {
        is_coded: false,
        reference: Reference::Previous,
        motion: [0; 2],
        quant: 0,
        dc: 0,
        coefficient_count: 0,
        next_index: 0,
        coefficients: NO_COEFFICIENTS,
    };
}

/// 1つのフレームの、ブロックごとの情報。
pub(super) struct FrameBlocks {
    /// 番号は`Layout`のとおり。
    pub blocks: Vec<Block>,
    /// 0でない交流成分のあるブロックの、ジグザグ順の係数。直流成分の場所は0のまま使わない。
    ///
    /// 記号の符号が0ビットの設定では、短いパケットでも、すべてのブロックのすべての係数が0でなくなる。
    /// その場合でも、大きさがブロックの数で決まるようにする。
    coefficients: Vec<[i16; 64]>,
    /// データのあるブロックの番号。符号化の順に並べる。
    coded: Vec<u32>,
    macro_modes: Vec<Mode>,
}

impl FrameBlocks {
    pub fn new(layout: &Layout) -> Result<Self, TheoraError> {
        Ok(Self {
            blocks: try_vec(Block::UNCODED, layout.block_count())?,
            coefficients: reserved(layout.block_count())?,
            coded: reserved(layout.block_count())?,
            macro_modes: try_vec(Mode::InterNoMotion, layout.macro_blocks.len())?,
        })
    }

    /// `bits`の、`header`に続く部分を読む。
    pub fn read(
        &mut self,
        bits: &mut BitReader,
        header: &FrameHeader,
        layout: &Layout,
        setup: &Setup,
    ) {
        self.blocks.fill(Block::UNCODED);
        self.coded.clear();
        self.coefficients.clear();
        if header.is_intra {
            self.blocks.fill(Block {
                is_coded: true,
                reference: Reference::None,
                ..Block::UNCODED
            });
            self.coded.extend_from_slice(&layout.coded_order);
        } else {
            self.read_coded_flags(bits, layout);
            self.read_modes(bits, layout);
            self.read_motion_vectors(bits, layout);
        }
        self.read_quant_indices(bits, header.quant_count);
        self.read_coefficients(bits, layout, setup);
    }

    /// データのあるブロックがあるか。
    pub fn has_coded(&self) -> bool {
        self.blocks.iter().any(|block| block.is_coded)
    }

    /// ブロックのジグザグ順の係数。直流成分は含まず、交流成分がすべて0なら`None`を返す。
    pub fn ac_coefficients(&self, block: &Block) -> Option<&[i16; 64]> {
        self.coefficients.get(block.coefficients as usize)
    }

    /// 仕様の7.3節。
    fn read_coded_flags(&mut self, bits: &mut BitReader, layout: &Layout) {
        #[derive(Clone, Copy, PartialEq)]
        enum SuperBlock {
            Uncoded,
            Partial,
            Full,
        }

        // 一部だけの印がすべて並び、残りの印、ブロックごとの印の順に続く。
        let mut runs = Runs::new(long_run);
        let mut super_blocks: Vec<SuperBlock> = layout
            .super_block_sizes
            .iter()
            .map(|_| {
                if runs.next(bits) {
                    SuperBlock::Partial
                } else {
                    SuperBlock::Uncoded
                }
            })
            .collect();
        let mut runs = Runs::new(long_run);
        for super_block in &mut super_blocks {
            if *super_block == SuperBlock::Uncoded && runs.next(bits) {
                *super_block = SuperBlock::Full;
            }
        }
        let mut runs = Runs::new(short_run);
        let mut rest = layout.coded_order.as_slice();
        for (super_block, &size) in super_blocks.iter().zip(&layout.super_block_sizes) {
            let (numbers, next) = rest.split_at(size.into());
            rest = next;
            for &number in numbers {
                let is_coded = match super_block {
                    SuperBlock::Uncoded => false,
                    SuperBlock::Partial => runs.next(bits),
                    SuperBlock::Full => true,
                };
                if is_coded {
                    self.blocks[number as usize].is_coded = true;
                    self.coded.push(number);
                }
            }
        }
    }

    /// 仕様の7.4節。
    fn read_modes(&mut self, bits: &mut BitReader, layout: &Layout) {
        use Mode::*;

        /// 短い符号から順に割り当てる方法。
        const ALPHABETS: [[Mode; 8]; 6] = [
            [
                Last,
                Last2,
                Inter,
                InterNoMotion,
                Intra,
                GoldenNoMotion,
                Golden,
                Four,
            ],
            [
                Last,
                Last2,
                InterNoMotion,
                Inter,
                Intra,
                GoldenNoMotion,
                Golden,
                Four,
            ],
            [
                Last,
                Inter,
                Last2,
                InterNoMotion,
                Intra,
                GoldenNoMotion,
                Golden,
                Four,
            ],
            [
                Last,
                Inter,
                InterNoMotion,
                Last2,
                Intra,
                GoldenNoMotion,
                Golden,
                Four,
            ],
            [
                InterNoMotion,
                Last,
                Last2,
                Inter,
                Intra,
                GoldenNoMotion,
                Golden,
                Four,
            ],
            [
                InterNoMotion,
                GoldenNoMotion,
                Last,
                Last2,
                Inter,
                Intra,
                Golden,
                Four,
            ],
        ];

        let scheme = bits.read(3) as usize;
        let alphabet = match scheme {
            0 => {
                let mut alphabet = [InterNoMotion; 8];
                for mode in Mode::ALL {
                    alphabet[bits.read(3) as usize] = mode;
                }
                Some(alphabet)
            }
            7 => None,
            _ => Some(ALPHABETS[scheme - 1]),
        };
        for (&position, mode) in layout.macro_blocks.iter().zip(&mut self.macro_modes) {
            let has_luma = luma_blocks(layout, position)
                .iter()
                .any(|&number| self.blocks[number].is_coded);
            *mode = match alphabet {
                _ if !has_luma => InterNoMotion,
                Some(alphabet) => {
                    // 1の数が番号になる。7つ続くと、終わりの0がない。
                    let mut index = 0;
                    while index < 7 && bits.read_flag() {
                        index += 1;
                    }
                    alphabet[index]
                }
                None => Mode::ALL[bits.read(3) as usize],
            };
        }
    }

    /// 仕様の7.5節。
    fn read_motion_vectors(&mut self, bits: &mut BitReader, layout: &Layout) {
        let read_vector = if bits.read_flag() {
            read_fixed_vector
        } else {
            read_variable_vector
        };
        let mut last = [0; 2];
        let mut last2 = [0; 2];
        for (&position, &mode) in layout.macro_blocks.iter().zip(&self.macro_modes) {
            let luma = luma_blocks(layout, position);
            let mut vectors = [[0; 2]; 4];
            match mode {
                Mode::InterNoMotion | Mode::Intra | Mode::GoldenNoMotion => {}
                Mode::Inter => {
                    let vector = read_vector(bits);
                    (last, last2) = (vector, last);
                    vectors = [vector; 4];
                }
                Mode::Last => vectors = [last; 4],
                Mode::Last2 => {
                    (last, last2) = (last2, last);
                    vectors = [last; 4];
                }
                Mode::Golden => vectors = [read_vector(bits); 4],
                Mode::Four => {
                    let mut newest = [0; 2];
                    for (vector, &number) in vectors.iter_mut().zip(&luma) {
                        if self.blocks[number].is_coded {
                            newest = read_vector(bits);
                            *vector = newest;
                        }
                    }
                    (last, last2) = (newest, last);
                }
            }
            let reference = mode.reference();
            for (&number, motion) in luma.iter().zip(vectors) {
                let block = &mut self.blocks[number];
                block.reference = reference;
                block.motion = motion;
            }
            set_chroma(&mut self.blocks, layout, position, reference, &vectors);
        }
    }

    /// 仕様の7.6節。
    fn read_quant_indices(&mut self, bits: &mut BitReader, quant_count: usize) {
        for quant in 0..quant_count - 1 {
            let mut runs = Runs::new(long_run);
            for &number in &self.coded {
                let block = &mut self.blocks[number as usize];
                if usize::from(block.quant) == quant && runs.next(bits) {
                    block.quant += 1;
                }
            }
        }
    }

    /// 仕様の7.7節。
    fn read_coefficients(&mut self, bits: &mut BitReader, layout: &Layout, setup: &Setup) {
        let luma_end = layout.planes[1].first_block;
        let mut tables = [0; 2];
        // 残りのブロックの係数がすべて0であることを表す印が、続く数。
        let mut end_run = 0;
        for index in 0..64_u8 {
            if index < 2 {
                tables = [bits.read(4), bits.read(4)].map(|table| table as usize);
            }
            let group = match index {
                0 => 0,
                1..=5 => 1,
                6..=14 => 2,
                15..=27 => 3,
                _ => 4,
            };
            let trees: [&HuffmanTree; 2] =
                tables.map(|table| &setup.huffman[group * HUFFMAN_GROUP_SIZE + table]);

            // 係数が残っているブロックだけを、次の位置のために残す。
            let mut kept = 0;
            for at in 0..self.coded.len() {
                let number = self.coded[at];
                let block = &mut self.blocks[number as usize];
                if block.next_index == index {
                    block.coefficient_count = index;
                    if end_run > 0 {
                        end_run -= 1;
                        continue;
                    }
                    let tree = trees[usize::from(number as usize >= luma_end)];
                    match Token::read(tree, bits) {
                        Token::EndRun(count) => {
                            end_run = count - 1;
                            continue;
                        }
                        Token::Zeros(count) => block.next_index += count,
                        Token::Value { zeros, value } => {
                            let position = index + zeros;
                            block.next_index = position + 1;
                            block.coefficient_count = position + 1;
                            if position == 0 {
                                block.dc = value;
                            } else if position < 64 {
                                if block.coefficients == NO_COEFFICIENTS {
                                    block.coefficients = self.coefficients.len() as u32;
                                    // ブロックごとに1つまでなので、確保してある量を超えない。
                                    self.coefficients.push([0; 64]);
                                }
                                self.coefficients[block.coefficients as usize]
                                    [usize::from(position)] = value;
                            }
                        }
                    }
                }
                self.coded[kept] = number;
                kept += 1;
            }
            self.coded.truncate(kept);
        }
    }
}

/// マクロブロックの輝度のブロックの番号。左下、右下、左上、右上の順。
fn luma_blocks(layout: &Layout, [column, row]: [u16; 2]) -> [usize; 4] {
    let columns = layout.planes[0].columns;
    let first = usize::from(row) * 2 * columns + usize::from(column) * 2;
    [first, first + 1, first + columns, first + columns + 1]
}

/// マクロブロックの色差のブロックに、輝度の4つのブロックの動きベクトルの平均を設定する。
fn set_chroma(
    blocks: &mut [Block],
    layout: &Layout,
    position: [u16; 2],
    reference: Reference,
    vectors: &[MotionVector; 4],
) {
    let [column, row] = position.map(usize::from);
    let [luma, chroma @ ..] = &layout.planes;
    // 1つのマクロブロックに含まれる、色差のブロックの列と行の数。
    let columns = 2 * chroma[0].columns / luma.columns;
    let rows = 2 * chroma[0].rows / luma.rows;
    for y in 0..rows {
        for x in 0..columns {
            let covered = || {
                (0..4)
                    .filter(move |&index| index % 2 * columns / 2 == x && index / 2 * rows / 2 == y)
            };
            let count = covered().count() as i32;
            let motion = std::array::from_fn(|axis| {
                let sum: i32 = covered().map(|index| i32::from(vectors[index][axis])).sum();
                // 最も近い整数。中間の値は、0から遠い方にする。
                ((2 * sum + sum.signum() * count) / (2 * count)) as i8
            });
            for plane in chroma {
                let number =
                    plane.first_block + (row * rows + y) * plane.columns + column * columns + x;
                let block = &mut blocks[number];
                block.reference = reference;
                block.motion = motion;
            }
        }
    }
}

/// マクロブロックの予測の方法。
#[derive(Debug, Clone, Copy)]
enum Mode {
    InterNoMotion,
    Intra,
    Inter,
    /// 最後に使った動きベクトルを使う。
    Last,
    /// 最後から2番目に使った動きベクトルを使う。
    Last2,
    GoldenNoMotion,
    Golden,
    /// 輝度の4つのブロックに、別々の動きベクトルを使う。
    Four,
}

impl Mode {
    /// 仕様の番号の順。
    const ALL: [Self; 8] = [
        Self::InterNoMotion,
        Self::Intra,
        Self::Inter,
        Self::Last,
        Self::Last2,
        Self::GoldenNoMotion,
        Self::Golden,
        Self::Four,
    ];

    fn reference(self) -> Reference {
        match self {
            Self::Intra => Reference::None,
            Self::GoldenNoMotion | Self::Golden => Reference::Golden,
            Self::InterNoMotion | Self::Inter | Self::Last | Self::Last2 | Self::Four => {
                Reference::Previous
            }
        }
    }
}

/// 連長圧縮された、印の列(仕様の7.2節)。
struct Runs {
    read_length: fn(&mut BitReader) -> u32,
    value: bool,
    rest: u32,
    /// 次の連続の値を、反転ではなく、データから読む。
    reads_value: bool,
}

/// 長い連続で表せる最大の長さ。
const MAX_LONG_RUN: u32 = 4129;

impl Runs {
    fn new(read_length: fn(&mut BitReader) -> u32) -> Self {
        Self {
            read_length,
            value: false,
            rest: 0,
            reads_value: true,
        }
    }

    fn next(&mut self, bits: &mut BitReader) -> bool {
        if self.rest == 0 {
            self.value = if self.reads_value {
                bits.read_flag()
            } else {
                !self.value
            };
            self.rest = (self.read_length)(bits);
            self.reads_value = self.rest == MAX_LONG_RUN;
        }
        self.rest -= 1;
        self.value
    }
}

/// 続く1の数で選ぶ、最小の長さと追加のビットの数。
fn read_run(bits: &mut BitReader, table: &[(u32, u32)]) -> u32 {
    let mut index = 0;
    while index + 1 < table.len() && bits.read_flag() {
        index += 1;
    }
    let (start, count) = table[index];
    start + bits.read(count)
}

fn long_run(bits: &mut BitReader) -> u32 {
    read_run(
        bits,
        &[(1, 0), (2, 1), (4, 1), (6, 2), (10, 3), (18, 4), (34, 12)],
    )
}

fn short_run(bits: &mut BitReader) -> u32 {
    read_run(bits, &[(1, 1), (3, 1), (5, 1), (7, 2), (11, 2), (15, 4)])
}

fn read_fixed_vector(bits: &mut BitReader) -> MotionVector {
    std::array::from_fn(|_| {
        let magnitude = bits.read(5);
        with_sign(bits, magnitude) as i8
    })
}

/// 仕様の表7.23。
fn read_variable_vector(bits: &mut BitReader) -> MotionVector {
    std::array::from_fn(|_| match bits.read(3) {
        0 => 0,
        1 => 1,
        2 => -1,
        prefix @ (3 | 4) => with_sign(bits, prefix - 1) as i8,
        prefix => {
            let count = prefix - 3;
            let magnitude = (1 << count) + bits.read(count);
            with_sign(bits, magnitude) as i8
        }
    })
}

/// 符号を読み、1なら負の数にする。
fn with_sign(bits: &mut BitReader, magnitude: u32) -> i16 {
    let value = magnitude as i16;
    if bits.read_flag() { -value } else { value }
}

/// 係数を表す記号(仕様の7.7.1節と7.7.2節)。
enum Token {
    /// 続くブロックの残りの係数が、すべて0になる。ブロックの数は1以上。
    EndRun(usize),
    /// 続く係数が0になる。
    Zeros(u8),
    /// 0が`zeros`個続いた後の、0でない係数。
    Value { zeros: u8, value: i16 },
}

impl Token {
    fn read(tree: &HuffmanTree, bits: &mut BitReader) -> Self {
        let kind = tree.read_token(bits);
        let value = |value| Self::Value { zeros: 0, value };
        match kind {
            0..=2 => Self::EndRun(usize::from(kind) + 1),
            3 => Self::EndRun(4 + bits.read(2) as usize),
            4 => Self::EndRun(8 + bits.read(3) as usize),
            5 => Self::EndRun(16 + bits.read(4) as usize),
            6 => match bits.read(12) {
                // 残りのすべてのブロック。
                0 => Self::EndRun(usize::MAX),
                count => Self::EndRun(count as usize),
            },
            7 => Self::Zeros(1 + bits.read(3) as u8),
            8 => Self::Zeros(1 + bits.read(6) as u8),
            9 => value(1),
            10 => value(-1),
            11 => value(2),
            12 => value(-2),
            13..=16 => value(with_sign(bits, u32::from(kind) - 10)),
            17..=22 => {
                let (start, count) =
                    [(7, 1), (9, 2), (13, 3), (21, 4), (37, 5), (69, 9)][usize::from(kind) - 17];
                let is_negative = bits.read_flag();
                let magnitude = start + bits.read(count) as i16;
                value(if is_negative { -magnitude } else { magnitude })
            }
            23..=27 => Self::Value {
                zeros: kind - 22,
                value: with_sign(bits, 1),
            },
            // 木の葉は5ビットなので、残りは28から31まで。
            _ => {
                let sign = if bits.read_flag() { -1 } else { 1 };
                match kind {
                    28 => Self::Value {
                        zeros: 6 + bits.read(2) as u8,
                        value: sign,
                    },
                    29 => Self::Value {
                        zeros: 10 + bits.read(3) as u8,
                        value: sign,
                    },
                    _ => {
                        let value = sign * (2 + bits.read(1) as i16);
                        let zeros = if kind == 30 {
                            1
                        } else {
                            2 + bits.read(1) as u8
                        };
                        Self::Value { zeros, value }
                    }
                }
            }
        }
    }
}
