//! 公式の符号化器が使わない設定を含む、でたらめな内容のVorbisストリーム。
//!
//! ヘッダーは仕様に合わせ、音声パケットの中身は乱数にする。どのようなビットの並びも、正しい木では復号できる。

use super::ogg::{
    Book,
    Config,
    Floor,
    LineClass,
    Lookup,
    Mapping,
    Random,
    Residue,
    ilog,
    packed_float,
};

/// 設定と、ブロックの種類の番号を付けたパケットを作る。
pub fn random_stream(seed: u64) -> (Config, Vec<(usize, Vec<u8>)>) {
    let random = &mut Random(seed);
    let channels = random.between(1, 8);
    let short = random.between(6, 9);
    let block_bits = [short, random.between(short, 11)];

    let mut books = Vec::new();
    let mut add = |book| {
        books.push(book);
        books.len() as u32 - 1
    };
    let floor_count = random.between(1, 2);
    let floors: Vec<Floor> = (0..floor_count)
        .map(|_| {
            if random.chance(40) {
                lsp_floor(random, &mut add)
            } else {
                line_floor(random, channels, block_bits[1], &mut add)
            }
        })
        .collect();
    let residue_count = random.between(1, 3);
    let mapping_count = random.between(1, 3);
    let mappings: Vec<Mapping> = (0..mapping_count)
        .map(|_| {
            let submaps: Vec<[u32; 2]> = (0..random.between(1, 3))
                .map(|_| [random.below(floor_count), random.below(residue_count)])
                .collect();
            let mut couplings = Vec::new();
            if channels > 1 {
                for _ in 0..random.below(4) {
                    let magnitude = random.below(channels);
                    let angle = (magnitude + random.between(1, channels - 1)) % channels;
                    couplings.push([magnitude, angle]);
                }
            }
            Mapping {
                channels: (0..channels)
                    .map(|_| random.below(submaps.len() as u32))
                    .collect(),
                submaps,
                couplings,
            }
        })
        .collect();
    let residues: Vec<Residue> = (0..residue_count)
        .map(|index| {
            // 種類2が扱う列の数の、最小公倍数。
            let mut unit = 1;
            for mapping in &mappings {
                for (submap, _) in (0..)
                    .zip(&mapping.submaps)
                    .filter(|(_, submap)| submap[1] == index)
                {
                    let channels = mapping.channels.iter().filter(|&&other| other == submap);
                    let count = channels.count().max(1);
                    unit = (unit..)
                        .step_by(unit)
                        .find(|value| value % count == 0)
                        .unwrap();
                }
            }
            residue(random, unit as u32, 1 << block_bits[1], &mut add)
        })
        .collect();
    let modes: Vec<(bool, u32)> = (0..random.between(1, 5))
        .map(|_| (random.chance(60), random.below(mapping_count)))
        .collect();
    let config = Config {
        channels,
        rate: random.between(8000, 48000),
        block_bits,
        comments: Vec::new(),
        books,
        floors,
        residues,
        mappings,
        modes,
    };
    let packets = (0..10)
        .map(|_| {
            let mode = random.below(config.modes.len() as u32) as usize;
            (mode, packet(random, &config, mode))
        })
        .collect();
    (config, packets)
}

fn packet(random: &mut Random, config: &Config, mode: usize) -> Vec<u8> {
    let mapping = &config.mappings[config.modes[mode].1 as usize];
    let [floor, _] = mapping.submaps[mapping.channels[0] as usize];
    // 種類0の途中で終わると、公式のライブラリは区分の全体を捨てるため、仕様の説明と結果が異なる。
    let has_kind_0 = mapping
        .submaps
        .iter()
        .any(|&[_, residue]| config.residues[residue as usize].kind == 0);
    let len = if has_kind_0 {
        2 * config.block_size(mode) as u32 * config.channels
    } else {
        // 短いパケットは途中で終わる。
        random.below(300 * config.channels)
    };
    config.packet(mode, |bits| {
        if let Floor::Line { multiplier: 3, .. } = config.floors[floor as usize] {
            // 両端の高さは7ビットで書くが、86以上は正しい値ではない。
            bits.flag(true);
            bits.put(random.below(86), 7);
            bits.put(random.below(86), 7);
        }
        for byte in random.bytes(len as usize) {
            bits.put(byte.into(), 8);
        }
    })
}

/// `count`個の葉を持つ、でたらめな木の符号の長さ。
fn tree(random: &mut Random, count: usize) -> Vec<u8> {
    let mut lengths = vec![0_u8];
    while lengths.len() < count {
        // 深い木も作るため、ときどき最後の葉を分ける。
        let index = if random.chance(30) {
            lengths.len() - 1
        } else {
            random.below(lengths.len() as u32) as usize
        };
        if lengths[index] < 32 {
            lengths[index] += 1;
            lengths.push(lengths[index]);
        }
    }
    // 葉が1つだけのときの長さは1と決められている。
    lengths[0] = lengths[0].max(1);
    lengths
}

/// `entries`個の番号を持つ表。
fn book(random: &mut Random, dimensions: u32, entries: usize) -> Book {
    let ordered = entries > 1 && random.chance(30);
    let unused = if ordered || random.chance(60) {
        0
    } else {
        random.below(entries as u32) as usize
    };
    let mut lengths = tree(random, entries - unused);
    lengths.resize(entries, 0);
    if ordered {
        lengths.sort_unstable();
    } else {
        for index in (1..entries).rev() {
            lengths.swap(index, random.below(index as u32 + 1) as usize);
        }
    }
    Book {
        dimensions,
        lengths,
        ordered,
        lookup: None,
    }
}

/// ベクトルのある表。値は、およそ`minimum`から`minimum + delta * 15`まで(どちらも1024分の1が単位)。
fn vector_book(random: &mut Random, dimensions: u32, minimum: i32, delta: i32) -> Book {
    let entries = random.between(1, 300) as usize;
    let kind = random.between(1, 2);
    let count = if kind == 1 {
        (1..)
            .take_while(|value: &usize| value.pow(dimensions) <= entries)
            .last()
            .unwrap()
    } else {
        entries * dimensions as usize
    };
    let value_bits = random.between(1, 4);
    Book {
        lookup: Some(Lookup {
            kind,
            minimum: packed_float(minimum, -10),
            delta: packed_float(delta, -10),
            value_bits,
            sequence: random.chance(30),
            values: (0..count).map(|_| random.below(1 << value_bits)).collect(),
        }),
        ..book(random, dimensions, entries)
    }
}

fn lsp_floor(random: &mut Random, add: &mut impl FnMut(Book) -> u32) -> Floor {
    let order = random.between(1, 12);
    let step = 3217 / (order as i32 + 1);
    let books = (0..random.between(1, 3))
        .map(|_| {
            let dimensions = random.between(1, 4);
            // 係数が、0から円周率までに、だんだん大きくなるように並べる。
            let mut book = vector_book(random, dimensions, step / 2, step / 16 + 1);
            book.lookup.as_mut().unwrap().sequence = true;
            add(book)
        })
        .collect();
    Floor::Lsp {
        order,
        rate: random.between(8000, 48000),
        bark_map_size: random.between(16, 512),
        amplitude_bits: random.between(1, 12),
        amplitude_offset: random.between(1, 20),
        books,
    }
}

fn line_floor(
    random: &mut Random,
    channels: u32,
    block_bits: u32,
    add: &mut impl FnMut(Book) -> u32,
) -> Floor {
    // 3は、最初のチャンネルでだけ、正しい値を選んで書ける。
    let multipliers: &[u32] = if channels == 1 {
        &[1, 2, 3, 4]
    } else {
        &[1, 2, 4]
    };
    let multiplier = multipliers[random.below(multipliers.len() as u32) as usize];
    let height = [256, 128, 86, 64][multiplier as usize - 1];
    let classes: Vec<LineClass> = (0..random.between(1, 3))
        .map(|_| {
            let subclass_bits = random.below(4);
            let master_entries = random.between(1, 64) as usize;
            LineClass {
                dimensions: random.between(1, 8),
                subclass_bits,
                master_book: if subclass_bits > 0 {
                    add(book(random, 1, master_entries))
                } else {
                    0
                },
                books: (0..1 << subclass_bits)
                    .map(|_| {
                        random.chance(80).then(|| {
                            let entries = random.between(1, height) as usize;
                            add(book(random, 1, entries))
                        })
                    })
                    .collect(),
            }
        })
        .collect();
    // 使う分類の番号の最大が、分類の数を決める。
    let mut partitions: Vec<u32> = (0..random.below(5))
        .map(|_| random.below(classes.len() as u32))
        .collect();
    partitions.push(classes.len() as u32 - 1);
    let count: u32 = partitions
        .iter()
        .map(|&class| classes[class as usize].dimensions)
        .sum();
    // ブロックより短い範囲と長い範囲。
    let range_bits = random.between(ilog(count + 1), block_bits.max(7));
    let mut positions: Vec<u32> = (1..1 << range_bits).collect();
    for index in (1..positions.len()).rev() {
        positions.swap(index, random.below(index as u32 + 1) as usize);
    }
    positions.truncate(count as usize);
    Floor::Line {
        partitions,
        classes,
        multiplier,
        range_bits,
        positions,
    }
}

fn residue(
    random: &mut Random,
    channel_unit: u32,
    block_size: u32,
    add: &mut impl FnMut(Book) -> u32,
) -> Residue {
    let kind = random.below(3);
    // 公式のライブラリは、種類2の範囲と区分が、チャンネルの数の倍数になっていることを前提とする。
    let unit = if kind == 2 { channel_unit } else { 1 };
    let partition_size = unit * 8 * random.between(1, 4);
    let class_count = random.between(1, 4);
    let class_dimensions = random.between(1, 3);
    let class_entries = class_count.pow(class_dimensions) as usize;
    let class_book = add(book(random, class_dimensions, class_entries));
    let mut books: Vec<[Option<u32>; 8]> = (0..class_count)
        .map(|_| {
            std::array::from_fn(|_| {
                random.chance(25).then(|| {
                    // 区分の大きさを割り切れる次元だけを使う。
                    let dimensions = [1, 2, 4, 8][random.below(4) as usize];
                    add(vector_book(random, dimensions, -40, 8))
                })
            })
        })
        .collect();
    // 1つも使わないとき、公式のライブラリは、仕様と違って分類の符号を読まない。
    books[0][0].get_or_insert_with(|| add(vector_book(random, 2, -40, 8)));
    Residue {
        kind,
        begin: unit * random.below(block_size / 8),
        end: unit * random.below(block_size),
        partition_size,
        class_book,
        books,
    }
}
