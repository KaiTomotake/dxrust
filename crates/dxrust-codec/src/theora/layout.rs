//! 画像の面、ブロック、スーパーブロック、マクロブロックの並び(仕様の2章)。

use super::{TheoraError, header::Identification, reserved};

/// ブロックの1辺の画素数。
pub(super) const BLOCK_SIZE: usize = 8;

/// 1つの色成分の面。行は、仕様と同じく下から上へ並べる。
#[derive(Debug, Clone, Copy)]
pub(super) struct Plane {
    /// 3つの面をつないだ配列の中での、最初の画素の位置。
    pub pixel_offset: usize,
    pub width: usize,
    /// 3つの面を通した、最初のブロックの番号。
    pub first_block: usize,
    pub columns: usize,
    pub rows: usize,
}

impl Plane {
    pub fn pixels(&self) -> std::ops::Range<usize> {
        self.pixel_offset..self.pixel_offset + self.width * self.rows * BLOCK_SIZE
    }
}

/// ブロックの番号は、面ごとに左下から行の順に付け、3つの面を通す。
pub(super) struct Layout {
    pub planes: [Plane; 3],
    /// 符号化の順に並べた、ブロックの番号。
    pub coded_order: Vec<u32>,
    /// 符号化の順に並べた、スーパーブロックごとのブロックの数。
    pub super_block_sizes: Vec<u8>,
    /// 符号化の順に並べた、マクロブロックの列と行。
    pub macro_blocks: Vec<[u16; 2]>,
}

/// スーパーブロックの中で、ブロックをたどる順。列と行で表す。
const BLOCK_CURVE: [[usize; 2]; 16] = [
    [0, 0],
    [1, 0],
    [1, 1],
    [0, 1],
    [0, 2],
    [0, 3],
    [1, 3],
    [1, 2],
    [2, 2],
    [2, 3],
    [3, 3],
    [3, 2],
    [3, 1],
    [2, 1],
    [2, 0],
    [3, 0],
];

/// スーパーブロックの中で、マクロブロックをたどる順。
const MACRO_BLOCK_CURVE: [[usize; 2]; 4] = [[0, 0], [0, 1], [1, 1], [1, 0]];

impl Layout {
    pub fn new(header: &Identification) -> Result<Self, TheoraError> {
        let [columns, rows] = [header.macro_columns * 2, header.macro_rows * 2];
        let halves = header.info.pixel_format.halves();
        let chroma_columns = columns >> usize::from(halves[0]);
        let chroma_rows = rows >> usize::from(halves[1]);
        let mut pixel_offset = 0;
        let mut first_block = 0;
        let planes = [
            [columns, rows],
            [chroma_columns, chroma_rows],
            [chroma_columns, chroma_rows],
        ]
        .map(|[columns, rows]| {
            let plane = Plane {
                pixel_offset,
                width: columns * BLOCK_SIZE,
                first_block,
                columns,
                rows,
            };
            first_block += columns * rows;
            pixel_offset += columns * rows * BLOCK_SIZE * BLOCK_SIZE;
            plane
        });

        let mut coded_order = reserved(first_block)?;
        let mut super_block_sizes = reserved(
            planes
                .iter()
                .map(|plane| plane.columns.div_ceil(4) * plane.rows.div_ceil(4))
                .sum(),
        )?;
        for plane in &planes {
            for [left, bottom] in super_blocks(plane.columns, plane.rows, 4) {
                let start = coded_order.len();
                coded_order.extend(
                    curve(&BLOCK_CURVE, [left, bottom], [plane.columns, plane.rows]).map(
                        |[column, row]| (plane.first_block + row * plane.columns + column) as u32,
                    ),
                );
                super_block_sizes.push((coded_order.len() - start) as u8);
            }
        }
        let size = [header.macro_columns, header.macro_rows];
        let mut macro_blocks = reserved(size[0] * size[1])?;
        for start in super_blocks(size[0], size[1], 2) {
            macro_blocks.extend(
                curve(&MACRO_BLOCK_CURVE, start, size).map(|position| position.map(|at| at as u16)),
            );
        }
        Ok(Self {
            planes,
            coded_order,
            super_block_sizes,
            macro_blocks,
        })
    }

    pub fn block_count(&self) -> usize {
        self.coded_order.len()
    }

    /// 3つの面の画素の数の合計。
    pub fn pixel_count(&self) -> usize {
        self.planes[2].pixels().end
    }
}

/// 1辺が`step`の区画の左下の位置を、行の順に返す。
fn super_blocks(columns: usize, rows: usize, step: usize) -> impl Iterator<Item = [usize; 2]> {
    (0..rows)
        .step_by(step)
        .flat_map(move |bottom| (0..columns).step_by(step).map(move |left| [left, bottom]))
}

/// `order`の順に、`start`からの位置を返す。`size`の外にあるものは除く。
fn curve(
    order: &[[usize; 2]],
    start: [usize; 2],
    size: [usize; 2],
) -> impl Iterator<Item = [usize; 2]> {
    order
        .iter()
        .map(move |offset| [start[0] + offset[0], start[1] + offset[1]])
        .filter(move |position| position[0] < size[0] && position[1] < size[1])
}
