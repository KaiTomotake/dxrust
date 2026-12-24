//! OggとVorbisの試験データの組み立て。復号する側の処理は使わない。

/// 値を下位のビットから順に並べる。
#[derive(Default)]
pub struct BitWriter {
    pub bytes: Vec<u8>,
    used: u32,
}

impl BitWriter {
    pub fn put(&mut self, value: u32, count: u32) {
        for bit in 0..count {
            if self.used == 0 {
                self.bytes.push(0);
            }
            let bit = (u64::from(value) >> bit & 1) as u8;
            *self.bytes.last_mut().unwrap() |= bit << self.used;
            self.used = (self.used + 1) % 8;
        }
    }

    pub fn flag(&mut self, value: bool) {
        self.put(value.into(), 1);
    }

    /// 書いたビットの数。
    pub fn bit_len(&self) -> usize {
        self.bytes.len() * 8 - (8 - self.used as usize) % 8
    }
}

pub fn ilog(value: u32) -> u32 {
    (0..=32).find(|&bits| u64::from(value) < 1 << bits).unwrap()
}

/// 1ページの内容。
#[derive(Clone)]
pub struct Page {
    pub flags: u8,
    pub granule: i64,
    pub serial: u32,
    pub sequence: u32,
    pub segments: Vec<u8>,
    pub body: Vec<u8>,
}

pub const CONTINUED: u8 = 1;
pub const FIRST: u8 = 2;
pub const LAST: u8 = 4;

impl Page {
    /// 完結したパケットだけのページ。
    pub fn new(flags: u8, granule: i64, serial: u32, sequence: u32, packets: &[&[u8]]) -> Self {
        let segments = packets
            .iter()
            .flat_map(|packet| {
                let full = std::iter::repeat_n(255, packet.len() / 255);
                full.chain([(packet.len() % 255) as u8])
            })
            .collect();
        Self {
            flags,
            granule,
            serial,
            sequence,
            segments,
            body: packets.concat(),
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut bytes = b"OggS\0".to_vec();
        bytes.push(self.flags);
        bytes.extend(self.granule.to_le_bytes());
        bytes.extend(self.serial.to_le_bytes());
        bytes.extend(self.sequence.to_le_bytes());
        bytes.extend([0; 4]);
        bytes.push(self.segments.len().try_into().unwrap());
        bytes.extend(&self.segments);
        bytes.extend(&self.body);
        let crc = crc32(&bytes);
        bytes[22..26].copy_from_slice(&crc.to_le_bytes());
        bytes
    }

    /// ファイルの内容をページに分ける。壊れたデータには使えない。
    pub fn parse_all(mut bytes: &[u8]) -> Vec<Self> {
        let mut pages = Vec::new();
        while !bytes.is_empty() {
            assert_eq!(&bytes[..5], b"OggS\0");
            let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            let start = 27 + usize::from(bytes[26]);
            let segments = bytes[27..start].to_vec();
            let end = start
                + segments
                    .iter()
                    .map(|&size| usize::from(size))
                    .sum::<usize>();
            let page = Self {
                flags: bytes[5],
                granule: i64::from_le_bytes(bytes[6..14].try_into().unwrap()),
                serial: word(14),
                sequence: word(18),
                segments,
                body: bytes[start..end].to_vec(),
            };
            assert_eq!(page.bytes(), bytes[..end]);
            pages.push(page);
            bytes = &bytes[end..];
        }
        pages
    }

    pub fn join(pages: &[Self]) -> Vec<u8> {
        pages.iter().flat_map(Self::bytes).collect()
    }
}

/// 仕様の定義どおりに、1ビットずつ割り算をする。
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0_u32;
    for &byte in bytes {
        for bit in (0..8).rev() {
            let carry = crc >> 31 ^ u32::from(byte >> bit & 1);
            crc <<= 1;
            if carry != 0 {
                crc ^= 0x04C1_1DB7;
            }
        }
    }
    crc
}

/// 決まった順序の、偏りの少ない数。
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u32 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ value >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ value >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((value ^ value >> 31) >> 32) as u32
    }

    /// `end`より小さい数。
    pub fn below(&mut self, end: u32) -> u32 {
        ((u64::from(self.next()) * u64::from(end)) >> 32) as u32
    }

    /// `start`以上`end`以下の数。
    pub fn between(&mut self, start: u32, end: u32) -> u32 {
        start + self.below(end - start + 1)
    }

    pub fn chance(&mut self, percent: u32) -> bool {
        self.below(100) < percent
    }

    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
}

#[derive(Clone)]
pub struct Book {
    pub dimensions: u32,
    /// 番号ごとの符号の長さ。使わない番号は0。
    pub lengths: Vec<u8>,
    pub ordered: bool,
    pub lookup: Option<Lookup>,
}

#[derive(Clone)]
pub struct Lookup {
    pub kind: u32,
    /// 仕様の形式の浮動小数点数。`packed_float`で作る。
    pub minimum: u32,
    pub delta: u32,
    pub value_bits: u32,
    pub sequence: bool,
    pub values: Vec<u32>,
}

/// `mantissa * 2^exponent`を、仕様の形式で表す。
pub fn packed_float(mantissa: i32, exponent: i32) -> u32 {
    u32::from(mantissa < 0) << 31 | ((exponent + 788) as u32) << 21 | mantissa.unsigned_abs()
}

impl Book {
    /// ベクトルのない表。
    pub fn scalar(lengths: &[u8]) -> Self {
        Self {
            dimensions: 1,
            lengths: lengths.to_vec(),
            ordered: false,
            lookup: None,
        }
    }

    pub fn write(&self, bits: &mut BitWriter) {
        bits.put(0x56_4342, 24);
        bits.put(self.dimensions, 16);
        bits.put(self.lengths.len() as u32, 24);
        bits.flag(self.ordered);
        if self.ordered {
            let mut len = self.lengths[0];
            bits.put(u32::from(len) - 1, 5);
            let mut done = 0;
            while done < self.lengths.len() {
                let count = self.lengths.iter().filter(|&&other| other == len).count();
                bits.put(count as u32, ilog((self.lengths.len() - done) as u32));
                done += count;
                len += 1;
            }
        } else {
            let sparse = self.lengths.contains(&0);
            bits.flag(sparse);
            for &len in &self.lengths {
                if sparse {
                    bits.flag(len > 0);
                }
                if len > 0 {
                    bits.put(u32::from(len) - 1, 5);
                }
            }
        }
        match &self.lookup {
            None => bits.put(0, 4),
            Some(lookup) => {
                bits.put(lookup.kind, 4);
                bits.put(lookup.minimum, 32);
                bits.put(lookup.delta, 32);
                bits.put(lookup.value_bits - 1, 4);
                bits.flag(lookup.sequence);
                for &value in &lookup.values {
                    bits.put(value, lookup.value_bits);
                }
            }
        }
    }
}

#[derive(Clone)]
pub enum Floor {
    Lsp {
        order: u32,
        rate: u32,
        bark_map_size: u32,
        amplitude_bits: u32,
        amplitude_offset: u32,
        books: Vec<u32>,
    },
    Line {
        partitions: Vec<u32>,
        classes: Vec<LineClass>,
        multiplier: u32,
        range_bits: u32,
        positions: Vec<u32>,
    },
}

#[derive(Clone)]
pub struct LineClass {
    pub dimensions: u32,
    pub subclass_bits: u32,
    pub master_book: u32,
    pub books: Vec<Option<u32>>,
}

#[derive(Clone)]
pub struct Residue {
    pub kind: u32,
    pub begin: u32,
    pub end: u32,
    pub partition_size: u32,
    pub class_book: u32,
    pub books: Vec<[Option<u32>; 8]>,
}

#[derive(Clone)]
pub struct Mapping {
    /// `floors`と`residues`の番号。
    pub submaps: Vec<[u32; 2]>,
    pub couplings: Vec<[u32; 2]>,
    /// チャンネルごとの`submaps`の番号。
    pub channels: Vec<u32>,
}

/// ヘッダーの内容。
#[derive(Clone)]
pub struct Config {
    pub channels: u32,
    pub rate: u32,
    /// ブロックの大きさの、2を底とする対数。
    pub block_bits: [u32; 2],
    pub comments: Vec<Vec<u8>>,
    pub books: Vec<Book>,
    pub floors: Vec<Floor>,
    pub residues: Vec<Residue>,
    pub mappings: Vec<Mapping>,
    /// ブロックが長いかと、`mappings`の番号。
    pub modes: Vec<(bool, u32)>,
}

impl Config {
    pub fn headers(&self) -> [Vec<u8>; 3] {
        [self.identification(), self.comment(), self.setup()]
    }

    fn identification(&self) -> Vec<u8> {
        let mut bits = BitWriter::default();
        start(&mut bits, 1);
        bits.put(0, 32);
        bits.put(self.channels, 8);
        bits.put(self.rate, 32);
        for _ in 0..3 {
            bits.put(0, 32);
        }
        for size in self.block_bits {
            bits.put(size, 4);
        }
        bits.flag(true);
        bits.bytes
    }

    fn comment(&self) -> Vec<u8> {
        let mut bytes = b"\x03vorbis\x04\0\0\0test".to_vec();
        bytes.extend((self.comments.len() as u32).to_le_bytes());
        for comment in &self.comments {
            bytes.extend((comment.len() as u32).to_le_bytes());
            bytes.extend(comment);
        }
        bytes.push(1);
        bytes
    }

    fn setup(&self) -> Vec<u8> {
        let mut bits = BitWriter::default();
        let bits = &mut bits;
        start(bits, 5);
        bits.put(self.books.len() as u32 - 1, 8);
        for book in &self.books {
            book.write(bits);
        }
        bits.put(0, 6);
        bits.put(0, 16);
        bits.put(self.floors.len() as u32 - 1, 6);
        for floor in &self.floors {
            floor.write(bits);
        }
        bits.put(self.residues.len() as u32 - 1, 6);
        for residue in &self.residues {
            residue.write(bits);
        }
        bits.put(self.mappings.len() as u32 - 1, 6);
        for mapping in &self.mappings {
            mapping.write(bits, self.channels);
        }
        bits.put(self.modes.len() as u32 - 1, 6);
        for &(is_long, mapping) in &self.modes {
            bits.flag(is_long);
            bits.put(0, 32);
            bits.put(mapping, 8);
        }
        bits.flag(true);
        std::mem::take(&mut bits.bytes)
    }

    /// 番号`mode`のブロックのパケット。`body`で、ブロックの種類に続くビットを書く。
    pub fn packet(&self, mode: usize, body: impl FnOnce(&mut BitWriter)) -> Vec<u8> {
        let mut bits = BitWriter::default();
        bits.put(0, 1);
        bits.put(mode as u32, ilog(self.modes.len() as u32 - 1));
        if self.modes[mode].0 {
            bits.put(3, 2);
        }
        body(&mut bits);
        bits.bytes
    }

    /// `mode`のブロックの大きさ。
    pub fn block_size(&self, mode: usize) -> usize {
        1 << self.block_bits[usize::from(self.modes[mode].0)]
    }

    /// 前のブロックの中央から次のブロックの中央までの長さ。
    pub fn block_len(&self, previous: usize, mode: usize) -> usize {
        (self.block_size(previous) + self.block_size(mode)) / 4
    }

    /// `packets`からストリームを作る。`packets`は、ブロックの種類の番号と内容。
    ///
    /// 1ページに2つずつ入れ、入りきらないパケットは続きのページに分ける。
    pub fn pages(&self, serial: u32, packets: &[(usize, Vec<u8>)]) -> Vec<Page> {
        let [identification, comment, setup] = self.headers();
        let mut pages = vec![Page::new(FIRST, 0, serial, 0, &[&identification])];
        add_packets(&mut pages, 0, &[&comment, &setup]);
        let mut granule = 0;
        let mut previous = None;
        for packets in packets.chunks(2) {
            let mut bodies: Vec<&[u8]> = Vec::new();
            for (mode, body) in packets {
                if let Some(previous) = previous {
                    granule += self.block_len(previous, *mode) as i64;
                }
                previous = Some(*mode);
                bodies.push(body);
            }
            add_packets(&mut pages, granule, &bodies);
        }
        pages.last_mut().unwrap().flags |= LAST;
        pages
    }
}

/// `packets`を新しいページから入れる。最後のページの位置だけを`granule`とする。
pub fn add_packets(pages: &mut Vec<Page>, granule: i64, packets: &[&[u8]]) {
    let serial = pages[0].serial;
    let all = Page::new(0, granule, serial, 0, packets);
    let mut body = all.body.as_slice();
    let mut flags = 0;
    let count = all.segments.len().div_ceil(255);
    for (index, segments) in all.segments.chunks(255).enumerate() {
        let (now, rest) = body.split_at(segments.iter().map(|&size| usize::from(size)).sum());
        body = rest;
        // 途中のページで終わるパケットの位置は書かない。位置の抜けたページとして扱われる。
        pages.push(Page {
            flags,
            granule: if index + 1 == count { granule } else { -1 },
            serial,
            sequence: pages.len() as u32,
            segments: segments.to_vec(),
            body: now.to_vec(),
        });
        flags = if segments.last() == Some(&255) {
            CONTINUED
        } else {
            0
        };
    }
}

fn start(bits: &mut BitWriter, kind: u8) {
    for &byte in [kind].iter().chain(b"vorbis") {
        bits.put(byte.into(), 8);
    }
}

impl Floor {
    fn write(&self, bits: &mut BitWriter) {
        match self {
            Self::Lsp {
                order,
                rate,
                bark_map_size,
                amplitude_bits,
                amplitude_offset,
                books,
            } => {
                bits.put(0, 16);
                bits.put(*order, 8);
                bits.put(*rate, 16);
                bits.put(*bark_map_size, 16);
                bits.put(*amplitude_bits, 6);
                bits.put(*amplitude_offset, 8);
                bits.put(books.len() as u32 - 1, 4);
                for &book in books {
                    bits.put(book, 8);
                }
            }
            Self::Line {
                partitions,
                classes,
                multiplier,
                range_bits,
                positions,
            } => {
                bits.put(1, 16);
                bits.put(partitions.len() as u32, 5);
                for &class in partitions {
                    bits.put(class, 4);
                }
                for class in classes {
                    bits.put(class.dimensions - 1, 3);
                    bits.put(class.subclass_bits, 2);
                    if class.subclass_bits > 0 {
                        bits.put(class.master_book, 8);
                    }
                    for book in &class.books {
                        bits.put(book.map_or(0, |book| book + 1), 8);
                    }
                }
                bits.put(multiplier - 1, 2);
                bits.put(*range_bits, 4);
                for &position in positions {
                    bits.put(position, *range_bits);
                }
            }
        }
    }
}

impl Residue {
    fn write(&self, bits: &mut BitWriter) {
        bits.put(self.kind, 16);
        bits.put(self.begin, 24);
        bits.put(self.end, 24);
        bits.put(self.partition_size - 1, 24);
        bits.put(self.books.len() as u32 - 1, 6);
        bits.put(self.class_book, 8);
        for books in &self.books {
            let cascade = (0..8).fold(0, |cascade, pass| {
                cascade | u32::from(books[pass].is_some()) << pass
            });
            bits.put(cascade & 7, 3);
            bits.flag(cascade >> 3 != 0);
            if cascade >> 3 != 0 {
                bits.put(cascade >> 3, 5);
            }
        }
        for &book in self.books.iter().flatten().flatten() {
            bits.put(book, 8);
        }
    }
}

impl Mapping {
    fn write(&self, bits: &mut BitWriter, channels: u32) {
        bits.put(0, 16);
        bits.flag(self.submaps.len() > 1);
        if self.submaps.len() > 1 {
            bits.put(self.submaps.len() as u32 - 1, 4);
        }
        bits.flag(!self.couplings.is_empty());
        if !self.couplings.is_empty() {
            bits.put(self.couplings.len() as u32 - 1, 8);
            for &channel in self.couplings.iter().flatten() {
                bits.put(channel, ilog(channels - 1));
            }
        }
        bits.put(0, 2);
        if self.submaps.len() > 1 {
            for &submap in &self.channels {
                bits.put(submap, 4);
            }
        }
        for &[floor, residue] in &self.submaps {
            bits.put(0, 8);
            bits.put(floor, 8);
            bits.put(residue, 8);
        }
    }
}

/// 短いブロックが64、長いブロックが256の、小さなモノラルの設定。
pub fn small_config() -> Config {
    Config {
        channels: 1,
        rate: 8000,
        block_bits: [6, 8],
        comments: Vec::new(),
        books: vec![
            Book::scalar(&[1, 1]),
            Book {
                dimensions: 2,
                lengths: vec![2; 4],
                ordered: false,
                lookup: Some(Lookup {
                    kind: 1,
                    minimum: packed_float(-1, 0),
                    delta: packed_float(2, 0),
                    value_bits: 1,
                    sequence: false,
                    values: vec![0, 1],
                }),
            },
        ],
        floors: vec![Floor::Line {
            partitions: Vec::new(),
            classes: Vec::new(),
            multiplier: 1,
            range_bits: 7,
            positions: Vec::new(),
        }],
        residues: vec![Residue {
            kind: 1,
            begin: 0,
            end: 128,
            partition_size: 8,
            class_book: 0,
            books: vec![
                [Some(1), None, None, None, None, None, None, None],
                [None; 8],
            ],
        }],
        mappings: vec![Mapping {
            submaps: vec![[0, 0]],
            couplings: Vec::new(),
            channels: vec![0],
        }],
        modes: vec![(false, 0), (true, 0)],
    }
}

/// `small_config`のパケット。`modes`は、ブロックの種類の番号。
pub fn small_packets(modes: &[usize]) -> Vec<(usize, Vec<u8>)> {
    let config = small_config();
    let mut random = Random(1);
    modes
        .iter()
        .map(|&mode| {
            let packet = config.packet(mode, |bits| {
                bits.flag(true);
                bits.put(200, 8);
                bits.put(180, 8);
                for byte in random.bytes(40) {
                    bits.put(byte.into(), 8);
                }
            });
            (mode, packet)
        })
        .collect()
}

/// 音声のページに書かれた位置に`offset`を加える。
pub fn shift(pages: &mut [Page], offset: i64) {
    for page in pages.iter_mut().skip(2).filter(|page| page.granule != -1) {
        page.granule += offset;
    }
}
