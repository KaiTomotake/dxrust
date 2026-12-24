//! Theoraの試験データの組み立て。復号する側の処理は使わない。

use super::{
    BitWriter,
    ogg::{FIRST, LAST, Page, add_packets},
};

/// 設定ヘッダーと識別ヘッダーの内容。
#[derive(Clone)]
pub struct Config {
    pub version: [u32; 3],
    /// 符号化した画像の、マクロブロックの列と行の数。
    pub macro_blocks: [u32; 2],
    /// 表示する範囲の幅、高さ、左下の位置。
    pub picture: [u32; 4],
    pub frame_rate: [u32; 2],
    pub granule_shift: u32,
    /// 4:2:0は0、4:2:2は2、4:4:4は3。
    pub pixel_format: u32,
    pub reserved: u32,
    pub filter_limits: [u32; 64],
    pub ac_scale: [u32; 64],
    pub dc_scale: [u32; 64],
    pub matrices: Vec<[u32; 64]>,
    /// イントラの3つの面、インターの3つの面の順。
    pub ranges: [Ranges; 6],
    pub trees: Vec<Tree>,
}

/// 量子化の番号の範囲。
#[derive(Clone)]
pub enum Ranges {
    /// 最初の行列の番号と、範囲ごとの大きさと終わりの行列の番号。
    New(u32, Vec<(u32, u32)>),
    /// 直前のもの。
    Previous,
    /// 同じ面の、イントラのもの。
    Intra,
}

/// 係数を表す記号の、符号の木。
#[derive(Clone)]
pub enum Tree {
    Leaf(u32),
    Branch(Box<[Tree; 2]>),
}

impl Tree {
    /// `leaves`のそれぞれを、同じ長さか1つ違いの符号にする。
    pub fn balanced(leaves: &[u32]) -> Self {
        match leaves {
            [leaf] => Self::Leaf(*leaf),
            _ => {
                let (left, right) = leaves.split_at(leaves.len() / 2);
                Self::Branch(Box::new([Self::balanced(left), Self::balanced(right)]))
            }
        }
    }

    pub fn write(&self, bits: &mut BitWriter) {
        match self {
            Self::Leaf(token) => bits.put(32 | token, 6),
            Self::Branch(sides) => {
                bits.put(0, 1);
                sides.iter().for_each(|side| side.write(bits));
            }
        }
    }

    /// 記号の符号を、`0`と`1`の並びで返す。
    pub fn code(&self, token: u32) -> Option<String> {
        match self {
            Self::Leaf(leaf) => (*leaf == token).then(String::new),
            Self::Branch(sides) => {
                (0..2).find_map(|side| Some(format!("{side}{}", sides[side].code(token)?)))
            }
        }
    }
}

/// `values`の最大値を表せるビットの数で、すべてを書く。`count_bits`は、ビットの数を書くビットの数。
fn put_table(bits: &mut BitWriter, values: &[u32; 64], count_bits: u32, bias: u32) {
    let count = bit_width(*values.iter().max().unwrap()).max(bias);
    bits.put(count - bias, count_bits);
    for &value in values {
        bits.put(value, count);
    }
}

pub fn bit_width(value: u32) -> u32 {
    32 - value.leading_zeros()
}

impl Config {
    pub fn headers(&self) -> [Vec<u8>; 3] {
        [
            self.identification(),
            b"\x81theora\x04\0\0\0test\0\0\0\0".to_vec(),
            self.setup(),
        ]
    }

    fn identification(&self) -> Vec<u8> {
        let mut bits = BitWriter::default();
        for &byte in b"\x80theora" {
            bits.put(byte.into(), 8);
        }
        for version in self.version {
            bits.put(version, 8);
        }
        for size in self.macro_blocks {
            bits.put(size, 16);
        }
        let [width, height, x, y] = self.picture;
        bits.put(width, 24);
        bits.put(height, 24);
        bits.put(x, 8);
        bits.put(y, 8);
        for rate in self.frame_rate {
            bits.put(rate, 32);
        }
        // 画素の縦横比、色空間、ビットレート、品質。読み違いに気付くように、0以外にする。
        for (value, count) in [(3, 24), (2, 24), (1, 8), (12345, 24), (63, 6)] {
            bits.put(value, count);
        }
        bits.put(self.granule_shift, 5);
        bits.put(self.pixel_format, 2);
        bits.put(self.reserved, 3);
        bits.bytes
    }

    pub fn setup(&self) -> Vec<u8> {
        let mut bits = BitWriter::default();
        let bits = &mut bits;
        for &byte in b"\x82theora" {
            bits.put(byte.into(), 8);
        }
        put_table(bits, &self.filter_limits, 3, 0);
        put_table(bits, &self.ac_scale, 4, 1);
        put_table(bits, &self.dc_scale, 4, 1);
        let matrix_count = self.matrices.len() as u32;
        bits.put(matrix_count - 1, 9);
        for &value in self.matrices.iter().flatten() {
            bits.put(value, 8);
        }
        let index_bits = bit_width(matrix_count - 1);
        for (number, ranges) in self.ranges.iter().enumerate() {
            match ranges {
                Ranges::New(first, ranges) => {
                    if number > 0 {
                        bits.put(1, 1);
                    }
                    bits.put(*first, index_bits);
                    let mut start = 0;
                    for &(size, last) in ranges {
                        bits.put(size - 1, bit_width(62 - start));
                        bits.put(last, index_bits);
                        start += size;
                    }
                }
                Ranges::Previous => bits.put(0, if number < 3 { 1 } else { 2 }),
                Ranges::Intra => bits.put(0b01, 2),
            }
        }
        for tree in &self.trees {
            tree.write(bits);
        }
        std::mem::take(&mut bits.bytes)
    }

    /// 面ごとの、ブロックの列と行の数。
    pub fn planes(&self) -> [[u32; 2]; 3] {
        let [columns, rows] = self.macro_blocks.map(|size| size * 2);
        let chroma = match self.pixel_format {
            0 => [columns / 2, rows / 2],
            2 => [columns / 2, rows],
            _ => [columns, rows],
        };
        [[columns, rows], chroma, chroma]
    }

    /// 符号化の順に並べたブロックの、面、列、行。スーパーブロックごとに分ける。
    pub fn super_blocks(&self) -> Vec<Vec<[u32; 3]>> {
        /// 仕様の図2.4。上の行から並べる。
        const ORDER: [[u32; 4]; 4] = [[5, 6, 9, 10], [4, 7, 8, 11], [3, 2, 13, 12], [0, 1, 14, 15]];

        let mut super_blocks = Vec::new();
        for (plane, [columns, rows]) in (0..).zip(self.planes()) {
            for bottom in (0..rows).step_by(4) {
                for left in (0..columns).step_by(4) {
                    let mut blocks = vec![None; 16];
                    for (y, line) in (0..).zip(ORDER.iter().rev()) {
                        for (x, &number) in (0..).zip(line) {
                            if left + x < columns && bottom + y < rows {
                                blocks[number as usize] = Some([plane, left + x, bottom + y]);
                            }
                        }
                    }
                    super_blocks.push(blocks.into_iter().flatten().collect());
                }
            }
        }
        super_blocks
    }

    /// 符号化の順に並べたマクロブロックの、列と行。
    pub fn macro_block_order(&self) -> Vec<[u32; 2]> {
        let [columns, rows] = self.macro_blocks;
        let mut order = Vec::new();
        for bottom in (0..rows).step_by(2) {
            for left in (0..columns).step_by(2) {
                // 仕様の図2.6。
                for [x, y] in [[0, 0], [0, 1], [1, 1], [1, 0]] {
                    if left + x < columns && bottom + y < rows {
                        order.push([left + x, bottom + y]);
                    }
                }
            }
        }
        order
    }

    /// `packets`からストリームを作る。1ページに`packets_per_page`個ずつ入れる。
    ///
    /// 位置は、`is_key_frame`が真を返すパケットをキーフレームとして付ける。
    pub fn pages(&self, serial: u32, packets_per_page: usize, packets: &[Vec<u8>]) -> Vec<Page> {
        let [identification, comment, setup] = self.headers();
        let mut pages = vec![Page::new(FIRST, 0, serial, 0, &[&identification])];
        add_packets(&mut pages, 0, &[&comment, &setup]);
        let mut key = 0;
        for (index, group) in packets.chunks(packets_per_page).enumerate() {
            let first = index * packets_per_page;
            for (number, packet) in (first as i64..).zip(group) {
                if is_key_frame(packet) {
                    key = number;
                }
            }
            let last = (first + group.len() - 1) as i64;
            let granule = self.granule(key, last);
            let bodies: Vec<&[u8]> = group.iter().map(Vec::as_slice).collect();
            add_packets(&mut pages, granule, &bodies);
        }
        pages.last_mut().unwrap().flags |= LAST;
        pages
    }

    /// 0から数えた番号が`frame`で、その前のキーフレームが`key`のフレームの位置。
    pub fn granule(&self, key: i64, frame: i64) -> i64 {
        (key + 1) << self.granule_shift | (frame - key)
    }

    pub fn file(&self, packets: &[Vec<u8>]) -> Vec<u8> {
        Page::join(&self.pages(1, 2, packets))
    }
}

/// 最初の2ビットだけで判定する。
pub fn is_key_frame(packet: &[u8]) -> bool {
    packet.first().is_some_and(|byte| byte & 0xC0 == 0)
}

/// 係数を除いた、1つのフレームの内容。
#[derive(Clone)]
pub struct Frame {
    pub is_intra: bool,
    /// 1つから3つ。
    pub quant_indices: Vec<u32>,
    /// ブロックにデータがあるか。符号化の順。
    pub coded: Vec<bool>,
    /// 予測の方法を、短い符号から順に割り当てたもの。`None`なら、番号を3ビットで書く。
    pub scheme: Option<u32>,
    /// `scheme`が0のときの割り当て。
    pub alphabet: [u32; 8],
    /// 輝度のブロックにデータがあるマクロブロックの、予測の方法の番号。符号化の順。
    pub modes: Vec<u32>,
    pub has_fixed_vectors: bool,
    /// 書く順に並べた動きベクトル。
    pub vectors: Vec<[i32; 2]>,
    /// データのあるブロックごとの、`quant_indices`の番号。
    pub quants: Vec<u32>,
    /// 直流の輝度、直流の色差、交流の輝度、交流の色差に使う木の番号。
    pub tables: [u32; 4],
}

/// 仕様の表7.19。
pub const ALPHABETS: [[u32; 8]; 6] = [
    [3, 4, 2, 0, 1, 5, 6, 7],
    [3, 4, 0, 2, 1, 5, 6, 7],
    [3, 2, 4, 0, 1, 5, 6, 7],
    [3, 2, 0, 4, 1, 5, 6, 7],
    [0, 3, 4, 2, 1, 5, 6, 7],
    [0, 5, 3, 4, 2, 1, 6, 7],
];

impl Frame {
    /// すべてのブロックにデータのあるキーフレーム。
    pub fn intra(config: &Config, quant_index: u32) -> Self {
        let count = config.super_blocks().iter().map(Vec::len).sum();
        Self {
            is_intra: true,
            quant_indices: vec![quant_index],
            coded: vec![true; count],
            scheme: Some(1),
            alphabet: [0; 8],
            modes: Vec::new(),
            has_fixed_vectors: false,
            vectors: Vec::new(),
            quants: vec![0; count],
            tables: [0; 4],
        }
    }

    /// すべてのマクロブロックで、予測の方法が`mode`のフレーム。
    pub fn inter(config: &Config, quant_index: u32, mode: u32, vectors: &[[i32; 2]]) -> Self {
        Self {
            is_intra: false,
            modes: vec![mode; config.macro_block_order().len()],
            vectors: vectors.to_vec(),
            ..Self::intra(config, quant_index)
        }
    }

    /// 係数より前の部分を書く。
    fn write_head(&self, config: &Config, bits: &mut BitWriter) {
        bits.put(u32::from(!self.is_intra), 2);
        for (number, &index) in self.quant_indices.iter().enumerate() {
            bits.put(index, 6);
            if number < 2 {
                bits.put(u32::from(number + 1 < self.quant_indices.len()), 1);
            }
        }
        if self.is_intra {
            bits.put(0, 3);
        } else {
            self.write_coded(config, bits);
            match self.scheme {
                Some(scheme) => bits.put(scheme, 3),
                None => bits.put(7, 3),
            }
            let alphabet = match self.scheme {
                Some(0) => {
                    // 予測の方法の番号の順に、割り当てた符号の番号を書く。
                    for mode in 0..8 {
                        let code = self.alphabet.iter().position(|&other| other == mode);
                        bits.put(code.unwrap() as u32, 3);
                    }
                    self.alphabet
                }
                Some(scheme) => ALPHABETS[scheme as usize - 1],
                None => [0; 8],
            };
            for &mode in &self.modes {
                if self.scheme.is_some() {
                    let code = alphabet.iter().position(|&other| other == mode).unwrap();
                    for _ in 0..code {
                        bits.put(1, 1);
                    }
                    if code < 7 {
                        bits.put(0, 1);
                    }
                } else {
                    bits.put(mode, 3);
                }
            }
            bits.put(self.has_fixed_vectors.into(), 1);
            for &value in self.vectors.iter().flatten() {
                if self.has_fixed_vectors {
                    bits.put(value.unsigned_abs(), 5);
                    bits.put(u32::from(value < 0), 1);
                } else {
                    put_vector_code(bits, value);
                }
            }
        }
        // 番号の大きいものを、1つずつ除いていく。
        for pass in 0..self.quant_indices.len() as u32 - 1 {
            let flags: Vec<bool> = self
                .quants
                .iter()
                .filter(|&&quant| quant >= pass)
                .map(|&quant| quant > pass)
                .collect();
            put_long_runs(bits, &flags);
        }
    }

    fn write_coded(&self, config: &Config, bits: &mut BitWriter) {
        let mut rest = self.coded.as_slice();
        let mut groups = Vec::new();
        for super_block in config.super_blocks() {
            let (group, next) = rest.split_at(super_block.len());
            groups.push(group);
            rest = next;
        }
        let is_partial = |group: &&[bool]| group.contains(&true) && group.contains(&false);
        let partial: Vec<bool> = groups.iter().map(is_partial).collect();
        put_long_runs(bits, &partial);
        let full: Vec<bool> = groups
            .iter()
            .filter(|group| !is_partial(group))
            .map(|group| group[0])
            .collect();
        put_long_runs(bits, &full);
        put_short_runs(
            bits,
            &groups
                .into_iter()
                .filter(is_partial)
                .flatten()
                .copied()
                .collect::<Vec<_>>(),
        );
    }

    /// 係数の記号を`choose`で選んで、パケットを作る。
    pub fn write_tokens(
        &self,
        config: &Config,
        mut choose: impl FnMut(&TokenContext) -> Token,
    ) -> Vec<u8> {
        let mut bits = BitWriter::default();
        self.write_head(config, &mut bits);
        let order: Vec<[u32; 3]> = config.super_blocks().concat();
        let blocks: Vec<[u32; 3]> = order
            .into_iter()
            .zip(&self.coded)
            .filter_map(|(block, coded)| coded.then_some(block))
            .collect();
        let mut next = vec![0; blocks.len()];
        let mut run = 0;
        for index in 0..64 {
            if index < 2 {
                bits.put(self.tables[index as usize * 2], 4);
                bits.put(self.tables[index as usize * 2 + 1], 4);
            }
            let group = [0, 1, 6, 15, 28]
                .iter()
                .rposition(|&start| start <= index)
                .unwrap();
            for (number, block) in blocks.iter().enumerate() {
                if next[number] != index {
                    continue;
                }
                if run == 0 {
                    let table = self.tables[usize::from(index > 0) * 2 + usize::from(block[0] > 0)];
                    let tree = &config.trees[group * 16 + table as usize];
                    let remaining = next.iter().filter(|&&next| next < 64).count() as u32;
                    let token = choose(&TokenContext {
                        number,
                        block: *block,
                        index,
                        remaining,
                        tree,
                    });
                    bits.put_str(&tree.code(token.kind).unwrap());
                    bits.put(token.extra, EXTRA_BITS[token.kind as usize]);
                    match token.end_run() {
                        Some(0) => run = remaining,
                        Some(count) => run = count,
                        None => {
                            next[number] += token.span();
                            continue;
                        }
                    }
                }
                run -= 1;
                next[number] = 64;
            }
        }
        bits.bytes
    }

    /// `coefficients(ブロックの面と列と行)`が返す、ジグザグ順の係数を書く。
    ///
    /// 0は、続く0でない係数とまとめずに、1つずつ書く。
    pub fn write(&self, config: &Config, coefficients: impl Fn([u32; 3]) -> [i32; 64]) -> Vec<u8> {
        self.write_tokens(config, |context| {
            let rest = &coefficients(context.block)[context.index as usize..];
            if rest.iter().all(|&value| value == 0) {
                Token { kind: 0, extra: 0 }
            } else if rest[0] == 0 {
                Token { kind: 7, extra: 0 }
            } else {
                Token::value(rest[0])
            }
        })
    }
}

/// 記号を選ぶための情報。
pub struct TokenContext<'a> {
    /// データのあるブロックの中での番号。
    pub number: usize,
    /// 面、列、行。
    pub block: [u32; 3],
    pub index: u32,
    /// 係数が残っているブロックの数。このブロックを含む。
    pub remaining: u32,
    pub tree: &'a Tree,
}

/// 係数を表す記号と、続く追加のビット。
#[derive(Debug, Clone, Copy)]
pub struct Token {
    pub kind: u32,
    pub extra: u32,
}

/// 記号ごとの追加のビットの数。仕様の表7.33と表7.38。
pub const EXTRA_BITS: [u32; 32] = [
    0, 0, 0, 2, 3, 4, 12, 3, 6, 0, 0, 0, 0, 1, 1, 1, 1, 2, 3, 4, 5, 6, 10, 1, 1, 1, 1, 1, 3, 4, 2,
    3,
];

impl Token {
    /// 1つの係数を表す記号。
    pub fn value(value: i32) -> Self {
        let sign = u32::from(value < 0);
        let magnitude = value.unsigned_abs();
        let (kind, extra) = match magnitude {
            1 | 2 => (7 + magnitude * 2 + sign, 0),
            3..=6 => (10 + magnitude, sign),
            _ => {
                let starts = [7, 9, 13, 21, 37, 69];
                let at = starts
                    .iter()
                    .rposition(|&start| start <= magnitude)
                    .unwrap();
                let kind = 17 + at as u32;
                (
                    kind,
                    sign << (EXTRA_BITS[kind as usize] - 1) | (magnitude - starts[at]),
                )
            }
        };
        Self { kind, extra }
    }

    /// 終わりになるブロックの数。0は残りのすべて。
    pub fn end_run(self) -> Option<u32> {
        [1, 2, 3, 4, 8, 16, 0]
            .get(self.kind as usize)
            .map(|start| start + self.extra)
    }

    /// 進む係数の数。
    pub fn span(self) -> u32 {
        match self.kind {
            7 | 8 => self.extra + 1,
            9..=22 => 1,
            23..=27 => self.kind - 21,
            28 => 7 + (self.extra & 3),
            29 => 11 + (self.extra & 7),
            30 => 2,
            31 => 3 + (self.extra & 1),
            _ => panic!("ブロックの終わりの記号です"),
        }
    }
}

/// 仕様の表7.23の符号。
fn put_vector_code(bits: &mut BitWriter, value: i32) {
    let magnitude = value.unsigned_abs();
    let sign = u32::from(value < 0);
    match magnitude {
        0 => bits.put_str("000"),
        1 => bits.put(0b001 + sign, 3),
        2 => bits.put(0b0110 + sign, 4),
        3 => bits.put(0b1000 + sign, 4),
        4..=7 => bits.put(0b101000 + (magnitude - 4) * 2 + sign, 6),
        8..=15 => bits.put(0b1100000 + (magnitude - 8) * 2 + sign, 7),
        _ => bits.put(0b11100000 + (magnitude - 16) * 2 + sign, 8),
    }
}

/// 同じ値の続く長さ。
fn runs(values: &[bool]) -> impl Iterator<Item = (bool, u32)> {
    values
        .chunk_by(|a, b| a == b)
        .map(|run| (run[0], run.len() as u32))
}

/// 仕様の7.2.1節。
pub fn put_long_runs(bits: &mut BitWriter, values: &[bool]) {
    let mut writes_value = true;
    for (value, mut len) in runs(values) {
        while len > 0 {
            if writes_value {
                bits.put(value.into(), 1);
            }
            let now = len.min(4129);
            match now {
                1 => bits.put_str("0"),
                2..=3 => bits.put(0b10 << 1 | (now - 2), 3),
                4..=5 => bits.put(0b110 << 1 | (now - 4), 4),
                6..=9 => bits.put(0b1110 << 2 | (now - 6), 6),
                10..=17 => bits.put(0b11110 << 3 | (now - 10), 8),
                18..=33 => bits.put(0b111110 << 4 | (now - 18), 10),
                _ => bits.put(0b111111 << 12 | (now - 34), 18),
            }
            writes_value = now == 4129;
            len -= now;
        }
    }
}

/// 仕様の7.2.2節。
fn put_short_runs(bits: &mut BitWriter, values: &[bool]) {
    for (number, (value, len)) in runs(values).enumerate() {
        if number == 0 {
            bits.put(value.into(), 1);
        }
        match len {
            1..=2 => bits.put(len - 1, 2),
            3..=4 => bits.put(0b10 << 1 | (len - 3), 3),
            5..=6 => bits.put(0b110 << 1 | (len - 5), 4),
            7..=10 => bits.put(0b1110 << 2 | (len - 7), 6),
            11..=14 => bits.put(0b11110 << 2 | (len - 11), 7),
            15..=30 => bits.put(0b11111 << 4 | (len - 15), 9),
            _ => panic!("続く長さが30を超えます"),
        }
    }
}

/// 逆量子化の行列の値が、量子化の番号0ですべて32、ほかでは交流成分だけ64になる設定。
///
/// 直流成分だけのブロックでは、直流成分の1が画素の1に当たる(仕様の7.9.4節)。
pub fn small_config(columns: u32, rows: u32) -> Config {
    let mut ac_scale = [200; 64];
    ac_scale[0] = 100;
    let ranges = || Ranges::New(0, vec![(63, 0)]);
    Config {
        version: [3, 2, 1],
        macro_blocks: [columns, rows],
        picture: [columns * 16, rows * 16, 0, 0],
        frame_rate: [30, 1],
        granule_shift: 6,
        pixel_format: 0,
        reserved: 0,
        filter_limits: [0; 64],
        ac_scale,
        dc_scale: [100; 64],
        matrices: vec![[8; 64]],
        ranges: std::array::from_fn(|_| ranges()),
        trees: vec![Tree::balanced(&(0..32).collect::<Vec<_>>()); 80],
    }
}

/// 面ごとの最初のブロックだけに直流成分を置く。ほかのブロックは、予測によって同じ値になる。
pub fn uniform(value: i32) -> impl Fn([u32; 3]) -> [i32; 64] {
    move |[_, column, row]| {
        let mut coefficients = [0; 64];
        if [column, row] == [0, 0] {
            coefficients[0] = value;
        }
        coefficients
    }
}

/// すべての画素が`level`のキーフレーム。
pub fn key(config: &Config, level: i32) -> Vec<u8> {
    Frame::intra(config, 0).write(config, uniform(level - 128))
}

/// 前のフレームのすべての画素に`change`を加えるフレーム。
pub fn delta(config: &Config, change: i32) -> Vec<u8> {
    Frame::inter(config, 0, 0, &[]).write(config, uniform(change))
}
