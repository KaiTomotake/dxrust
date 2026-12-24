//! ブロックの情報からの、画素の計算(仕様の7.8節から7.10節)。

use super::{
    blocks::{Block, FrameBlocks, MotionVector, Reference},
    header::FrameHeader,
    idct::inverse_dct,
    layout::{BLOCK_SIZE, Layout, Plane},
    setup::Setup,
};

/// ジグザグ順の位置から、自然な順の位置を求める表。
const ZIGZAG: [u8; 64] = {
    let mut order = [0; 64];
    let mut index = 0;
    let (mut row, mut column) = (0_usize, 0_usize);
    while index < 64 {
        order[index] = (row * 8 + column) as u8;
        // 行と列の和が偶数なら右上へ、奇数なら左下へ進む。
        if (row + column) % 2 == 0 {
            if column == 7 {
                row += 1;
            } else if row == 0 {
                column += 1;
            } else {
                row -= 1;
                column += 1;
            }
        } else if row == 7 {
            column += 1;
        } else if column == 0 {
            row += 1;
        } else {
            row += 1;
            column -= 1;
        }
        index += 1;
    }
    order
};

/// 予測に使う画像。3つの面をつないだ配列。
pub(super) struct References<'a> {
    pub previous: &'a [u8],
    pub golden: &'a [u8],
}

/// フレームの画像を`output`に書く。`output`の元の内容は使わない。
pub(super) fn reconstruct(
    header: &FrameHeader,
    layout: &Layout,
    setup: &Setup,
    blocks: &mut FrameBlocks,
    references: References,
    output: &mut [u8],
) {
    if !header.is_intra {
        // データのないブロックは、前のフレームと同じになる。
        output.copy_from_slice(references.previous);
    }
    let limit = setup.loop_filter_limits[usize::from(header.quant_indices[0])];
    for (index, plane) in layout.planes.iter().enumerate() {
        restore_dc(plane, &mut blocks.blocks);
        let matrices = [true, false].map(|is_intra| {
            header
                .quant_indices
                .map(|quant_index| setup.quant_matrix(is_intra, index, quant_index))
        });
        let pixels = plane.pixels();
        let references = References {
            previous: &references.previous[pixels.clone()],
            golden: &references.golden[pixels.clone()],
        };
        let output = &mut output[pixels];
        for row in 0..plane.rows {
            for column in 0..plane.columns {
                let block = &blocks.blocks[plane.first_block + row * plane.columns + column];
                if !block.is_coded {
                    continue;
                }
                let position = [column * BLOCK_SIZE, row * BLOCK_SIZE];
                let is_intra = block.reference == Reference::None;
                let matrices = &matrices[usize::from(!is_intra)];
                let mut pixels = predict(block, plane, position, &references, layout);
                add_residual(&mut pixels, block, blocks, matrices);
                for (y, line) in pixels.iter().enumerate() {
                    let start = (position[1] + y) * plane.width + position[0];
                    output[start..start + BLOCK_SIZE].copy_from_slice(line);
                }
            }
        }
        if limit > 0 {
            filter_edges(plane, &blocks.blocks, i32::from(limit), output);
        }
    }
}

/// 周りのブロックから予測した値を加え、直流成分を元に戻す(仕様の7.8節)。
fn restore_dc(plane: &Plane, blocks: &mut [Block]) {
    let blocks = &mut blocks[plane.first_block..][..plane.columns * plane.rows];
    // 参照する画像ごとの、最後の直流成分。
    let mut last = [0; 3];
    for row in 0..plane.rows {
        for column in 0..plane.columns {
            let number = row * plane.columns + column;
            let block = blocks[number];
            if !block.is_coded {
                continue;
            }
            let dc = |exists: bool, distance: usize| {
                let neighbor = exists.then(|| &blocks[number - distance])?;
                (neighbor.is_coded && neighbor.reference == block.reference)
                    .then_some(i32::from(neighbor.dc))
            };
            let has_left = column > 0;
            let has_below = row > 0;
            let left = dc(has_left, 1);
            let below_left = dc(has_left && has_below, plane.columns + 1);
            let below = dc(has_below, plane.columns);
            let below_right = dc(
                has_below && column + 1 < plane.columns,
                plane.columns.wrapping_sub(1),
            );
            let last = &mut last[block.reference as usize];
            let predicted =
                predict_dc(left, below_left, below, below_right).unwrap_or(i32::from(*last));
            let value = (i32::from(block.dc) + predicted) as i16;
            blocks[number].dc = value;
            *last = value;
        }
    }
}

/// 仕様の表7.47。使える値がなければ`None`を返す。
fn predict_dc(
    left: Option<i32>,
    below_left: Option<i32>,
    below: Option<i32>,
    below_right: Option<i32>,
) -> Option<i32> {
    Some(match (left, below_left, below, below_right) {
        (None, None, None, None) => return None,
        (Some(left), Some(below_left), Some(below), _) => {
            let value = (29 * left - 26 * below_left + 29 * below) / 32;
            // 予測が周りの値から離れすぎたときは、近くの値をそのまま使う。
            [below, left, below_left]
                .into_iter()
                .find(|neighbor| (value - neighbor).abs() > 128)
                .unwrap_or(value)
        }
        (Some(left), _, _, Some(below_right)) => (75 * left + 53 * below_right) / 128,
        (Some(left), None, Some(below), None) => (left + below) / 2,
        (Some(left), _, None, None) => left,
        (None, Some(below_left), Some(below), Some(below_right)) => {
            (3 * below_left + 10 * below + 3 * below_right) / 16
        }
        (None, Some(below_left), None, Some(below_right)) => (below_left + below_right) / 2,
        (None, _, Some(below), _) => below,
        (None, Some(below_left), None, None) => below_left,
        (None, None, None, Some(below_right)) => below_right,
    })
}

type Pixels = [[u8; BLOCK_SIZE]; BLOCK_SIZE];

/// 仕様の7.9.1節。`position`は、面の中でのブロックの左下の画素。
fn predict(
    block: &Block,
    plane: &Plane,
    position: [usize; 2],
    references: &References,
    layout: &Layout,
) -> Pixels {
    let source = match block.reference {
        Reference::None => return [[128; BLOCK_SIZE]; BLOCK_SIZE],
        Reference::Previous => references.previous,
        Reference::Golden => references.golden,
    };
    let [near, far] = whole_vectors(block.motion, plane, &layout.planes[0]);
    let first = copy_block(source, plane, position, near);
    if near == far {
        return first;
    }
    let second = copy_block(source, plane, position, far);
    std::array::from_fn(|y| {
        std::array::from_fn(|x| ((u16::from(first[y][x]) + u16::from(second[y][x])) >> 1) as u8)
    })
}

/// 端数を、0に近い方と遠い方に丸めた、画素単位の動きベクトル。
fn whole_vectors(motion: MotionVector, plane: &Plane, luma: &Plane) -> [[isize; 2]; 2] {
    // 間引いた面では、画素の4分の1が単位になる。
    let units =
        [2 * luma.columns / plane.columns, 2 * luma.rows / plane.rows].map(|unit| unit as isize);
    let motion = motion.map(isize::from);
    let near = [motion[0] / units[0], motion[1] / units[1]];
    let far = std::array::from_fn(|axis| near[axis] + (motion[axis] % units[axis]).signum());
    [near, far]
}

/// 参照する画像の一部を写す。画像の外は、最も近い端の画素とする。
fn copy_block(source: &[u8], plane: &Plane, position: [usize; 2], vector: [isize; 2]) -> Pixels {
    let height = plane.rows * BLOCK_SIZE;
    let left = position[0].checked_add_signed(vector[0]);
    let bottom = position[1].checked_add_signed(vector[1]);
    if let (Some(left), Some(bottom)) = (left, bottom)
        && left + BLOCK_SIZE <= plane.width
        && bottom + BLOCK_SIZE <= height
    {
        return std::array::from_fn(|y| {
            let start = (bottom + y) * plane.width + left;
            std::array::from_fn(|x| source[start + x])
        });
    }
    let clamp = |start: usize, vector: isize, offset: usize, size: usize| {
        (start + offset).saturating_add_signed(vector).min(size - 1)
    };
    std::array::from_fn(|y| {
        let row = clamp(position[1], vector[1], y, height);
        std::array::from_fn(|x| {
            source[row * plane.width + clamp(position[0], vector[0], x, plane.width)]
        })
    })
}

/// 仕様の7.9.2節から7.9.4節。`matrices`は、`Block::quant`ごとの逆量子化の行列。
fn add_residual(
    pixels: &mut Pixels,
    block: &Block,
    blocks: &FrameBlocks,
    matrices: &[[u16; 64]; 3],
) {
    let add = |pixel: &mut u8, residual: i16| {
        *pixel = (i32::from(*pixel) + i32::from(residual)).clamp(0, 255) as u8;
    };
    // 直流成分には、必ず最初の番号を使う。
    let dc = i32::from(block.dc) * i32::from(matrices[0][0]);
    if block.coefficient_count < 2 {
        let residual = ((dc + 15) >> 5) as i16;
        for pixel in pixels.as_flattened_mut() {
            add(pixel, residual);
        }
        return;
    }
    let mut coefficients = [0; 64];
    coefficients[0] = dc as i16;
    let matrix = &matrices[usize::from(block.quant)];
    if let Some(values) = blocks.ac_coefficients(block) {
        for (&value, position) in values.iter().zip(ZIGZAG).skip(1) {
            let position = usize::from(position);
            coefficients[position] = (i32::from(value) * i32::from(matrix[position])) as i16;
        }
    }
    let residual = inverse_dct(&coefficients);
    for (pixel, residual) in pixels.as_flattened_mut().iter_mut().zip(residual) {
        add(pixel, residual);
    }
}

/// データのあるブロックの境目をなめらかにする(仕様の7.10節)。`limit`は1以上。
fn filter_edges(plane: &Plane, blocks: &[Block], limit: i32, pixels: &mut [u8]) {
    let blocks = &blocks[plane.first_block..];
    let width = plane.width;
    for row in 0..plane.rows {
        for column in 0..plane.columns {
            let number = row * plane.columns + column;
            if !blocks[number].is_coded {
                continue;
            }
            let start = row * BLOCK_SIZE * width + column * BLOCK_SIZE;
            if column > 0 {
                filter_edge(pixels, start, 1, width, limit);
            }
            if row > 0 {
                filter_edge(pixels, start, width, 1, limit);
            }
            if column + 1 < plane.columns && !blocks[number + 1].is_coded {
                filter_edge(pixels, start + BLOCK_SIZE, 1, width, limit);
            }
            if row + 1 < plane.rows && !blocks[number + plane.columns].is_coded {
                filter_edge(pixels, start + BLOCK_SIZE * width, width, 1, limit);
            }
        }
    }
}

/// 1つの境目の8か所を処理する。
///
/// `start`は境目の直後の画素の位置、`across`は境目をまたぐ方向、`along`は境目に沿う方向の、隣の画素までの距離。
fn filter_edge(pixels: &mut [u8], start: usize, across: usize, along: usize, limit: i32) {
    for offset in 0..BLOCK_SIZE {
        let after = start + offset * along;
        let before = after - across;
        let value = |at: usize| i32::from(pixels[at]);
        let response = (value(before - across) - 3 * value(before) + 3 * value(after)
            - value(after + across)
            + 4)
            >> 3;
        // 差が小さければ境目をならし、大きければ本来の輪郭とみなして残す。
        let change = response.signum() * (limit - (response.abs() - limit).abs()).max(0);
        let first = (value(before) + change).clamp(0, 255) as u8;
        let second = (value(after) - change).clamp(0, 255) as u8;
        pixels[before] = first;
        pixels[after] = second;
    }
}
