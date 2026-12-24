//! 公式の符号化器が使わない設定を含む、でたらめな内容のTheoraストリーム。
//!
//! パケットは仕様に合わせ、途中で終わったり、余分なビットが残ったりしない。

use super::{
    ogg::Random,
    theora::{Config, EXTRA_BITS, Frame, Ranges, Token, TokenContext, Tree},
};

/// 設定と、フレームのパケットを作る。`max_size`は、マクロブロックの列と行の数の上限。
pub fn random_stream(seed: u64, max_size: u32) -> (Config, Vec<Vec<u8>>) {
    let random = &mut Random(seed);
    let config = random_config(random, max_size);
    let frame_count = random.between(3, 6);
    let mut packets = Vec::new();
    for number in 0..frame_count {
        // まれに、参照する画像のないフレームから始める。
        let is_intra = if number == 0 {
            random.chance(90)
        } else {
            random.chance(15)
        };
        if number > 0 && random.chance(8) {
            packets.push(Vec::new());
            continue;
        }
        let frame = random_frame(random, &config, is_intra);
        let end_chance = random.between(5, 60);
        packets
            .push(frame.write_tokens(&config, |context| random_token(random, context, end_chance)));
    }
    (config, packets)
}

fn random_config(random: &mut Random, max_size: u32) -> Config {
    let macro_blocks = [random.between(1, max_size), random.between(1, max_size)];
    let [width, height] = macro_blocks.map(|size| size * 16);
    let picture = if random.chance(50) {
        [width, height, 0, 0]
    } else {
        let [x, y] = [random.below(15), random.below(15)];
        [
            random.between(1, width - x),
            random.between(1, height - y),
            x,
            y,
        ]
    };
    let matrix_count = [1, 2, 3, 6, 384][random.below(5) as usize];
    let limit_bits = random.below(8);
    // 小さな値から、上限の4096に届く値まで。
    let scale_bits = [random.between(1, 16), random.between(1, 16)];
    let matrix_bits = random.between(1, 8);
    let ranges = std::array::from_fn(|number| {
        if number > 0 && random.chance(30) {
            Ranges::Previous
        } else if number >= 3 && random.chance(30) {
            Ranges::Intra
        } else {
            random_ranges(random, matrix_count)
        }
    });
    Config {
        version: [3, 2, random.below(3)],
        macro_blocks,
        picture,
        frame_rate: [random.between(1, 60), random.between(1, 3)],
        granule_shift: random.between(4, 31),
        pixel_format: [0, 2, 3][random.below(3) as usize],
        reserved: 0,
        filter_limits: std::array::from_fn(|_| random.below(1 << limit_bits)),
        ac_scale: std::array::from_fn(|_| random.below(1 << scale_bits[0])),
        dc_scale: std::array::from_fn(|_| random.below(1 << scale_bits[1])),
        matrices: (0..matrix_count)
            .map(|_| std::array::from_fn(|_| random.below(1 << matrix_bits)))
            .collect(),
        ranges,
        trees: (0..80).map(|_| random_tree(random)).collect(),
    }
}

fn random_ranges(random: &mut Random, matrix_count: u32) -> Ranges {
    let first = random.below(matrix_count);
    let max_size = [1, 10, 63][random.below(3) as usize];
    let mut ranges = Vec::new();
    let mut rest = 63;
    while rest > 0 {
        let size = random.between(1, max_size.min(rest));
        ranges.push((size, random.below(matrix_count)));
        rest -= size;
    }
    Ranges::New(first, ranges)
}

/// 0(ブロックの終わり)と9(値が1の係数)は必ず含める。
fn random_tree(random: &mut Random) -> Tree {
    let mut leaves: Vec<u32> = if random.chance(70) {
        (0..32).collect()
    } else {
        let count = random.below(31);
        [0, 9]
            .into_iter()
            .chain((0..count).map(|_| random.below(32)))
            .collect()
    };
    for index in (1..leaves.len()).rev() {
        leaves.swap(index, random.below(index as u32 + 1) as usize);
    }
    // 極端に長い符号も作る。
    let is_skewed = random.chance(15);
    split(random, &leaves, is_skewed)
}

fn split(random: &mut Random, leaves: &[u32], is_skewed: bool) -> Tree {
    if let [leaf] = leaves {
        return Tree::Leaf(*leaf);
    }
    let at = if is_skewed {
        1
    } else {
        random.between(1, leaves.len() as u32 - 1) as usize
    };
    let (left, right) = leaves.split_at(at);
    let mut sides = [
        split(random, left, is_skewed),
        split(random, right, is_skewed),
    ];
    if random.chance(50) {
        sides.reverse();
    }
    Tree::Branch(Box::new(sides))
}

fn random_frame(random: &mut Random, config: &Config, is_intra: bool) -> Frame {
    let mut frame = Frame::intra(config, random.below(64));
    for _ in 0..random.below(3) {
        frame.quant_indices.push(random.below(64));
    }
    frame.tables = std::array::from_fn(|_| random.below(16));
    if !is_intra {
        make_inter(random, config, &mut frame);
    }
    // 長い連続も短い連続も作る。
    let change = random.between(1, 100);
    let count = frame.quant_indices.len() as u32;
    let mut quant = 0;
    frame.quants = (0..frame.coded.iter().filter(|&&coded| coded).count())
        .map(|_| {
            if random.chance(change) {
                quant = random.below(count);
            }
            quant
        })
        .collect();
    frame
}

fn make_inter(random: &mut Random, config: &Config, frame: &mut Frame) {
    frame.is_intra = false;
    let super_blocks = config.super_blocks();
    let uncoded_chance = random.below(101);
    let partial_chance = random.below(101);
    let block_chance = random.between(10, 90);
    frame.coded.clear();
    for blocks in &super_blocks {
        let is_partial = random.chance(partial_chance);
        let is_coded = !random.chance(uncoded_chance);
        for _ in blocks {
            frame.coded.push(if is_partial {
                random.chance(block_chance)
            } else {
                is_coded
            });
        }
    }
    let coded: Vec<[u32; 3]> = super_blocks
        .concat()
        .into_iter()
        .zip(&frame.coded)
        .filter_map(|(block, coded)| coded.then_some(block))
        .collect();

    frame.scheme = [Some(random.below(7)), None][usize::from(random.chance(12))];
    frame.alphabet = [0, 1, 2, 3, 4, 5, 6, 7];
    for index in (1..8).rev() {
        frame
            .alphabet
            .swap(index, random.below(index as u32 + 1) as usize);
    }
    frame.has_fixed_vectors = random.chance(40);
    let vector_bits = random.between(1, 5);
    for [column, row] in config.macro_block_order() {
        let luma = [[0, 0], [1, 0], [0, 1], [1, 1]]
            .iter()
            .filter(|[x, y]| coded.contains(&[0, column * 2 + x, row * 2 + y]))
            .count();
        if luma == 0 {
            continue;
        }
        let mode = random.below(8);
        frame.modes.push(mode);
        let count = match mode {
            2 | 6 => 1,
            7 => luma,
            _ => 0,
        };
        for _ in 0..count {
            frame.vectors.push(std::array::from_fn(|_| {
                let magnitude = random.below(1 << vector_bits) as i32;
                if random.chance(50) {
                    -magnitude
                } else {
                    magnitude
                }
            }));
        }
    }
}

/// 木に含まれ、ブロックとフレームの終わりを超えない記号を選ぶ。
fn random_token(random: &mut Random, context: &TokenContext, end_chance: u32) -> Token {
    for _ in 0..20 {
        let kind = if random.chance(end_chance) {
            random.below(7)
        } else {
            random.between(7, 31)
        };
        if context.tree.code(kind).is_none() {
            continue;
        }
        let extra = random.below(1 << EXTRA_BITS[kind as usize]);
        // 残りのすべてのブロックを終える、特別な値も選ばれるようにする。
        let is_rest = kind == 6 && random.chance(20);
        let token = Token {
            kind,
            extra: if is_rest { 0 } else { extra },
        };
        let fits = match token.end_run() {
            Some(count) => count <= context.remaining,
            None => context.index + token.span() <= 64,
        };
        if fits {
            return token;
        }
    }
    Token { kind: 0, extra: 0 }
}
