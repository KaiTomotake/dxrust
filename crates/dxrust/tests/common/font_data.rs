//! フォントデータファイルの組み立てと読み取り。
//!
//! 原典の`DxFont.h`の構造体の定義と、LZ圧縮の形式から直接書いたもので、実装の処理は使わない。

#![allow(dead_code, reason = "試験の実行ファイルごとに、使う関数が異なるため")]

/// 1文字の情報。`FONTDATAFILECHARADATA`に当たる。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataChar {
    pub code: u32,
    pub x: i16,
    pub y: i16,
    pub advance: i16,
    pub width: u16,
    pub height: u16,
    /// 画素の濃さを、左上から順に並べたもの。最も濃い値は、1ビットでは1、4ビットでは15、8ビットでは255。
    pub levels: Vec<u8>,
}

impl DataChar {
    /// `rows`の文字ごとに`level`で濃さを決める。
    pub fn new(
        ch: char,
        [x, y, advance]: [i16; 3],
        rows: &[&str],
        level: impl Fn(u8) -> u8,
    ) -> Self {
        let width = rows.first().map_or(0, |row| row.len());
        assert!(rows.iter().all(|row| row.len() == width));
        Self {
            code: ch.into(),
            x,
            y,
            advance,
            width: width as u16,
            height: rows.len() as u16,
            levels: rows.iter().flat_map(|row| row.bytes()).map(level).collect(),
        }
    }
}

/// フォントデータファイルの内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataFont {
    pub version: u16,
    pub name: String,
    pub thickness: u16,
    pub size: u16,
    pub height: u16,
    pub add_height: u16,
    pub italic: u8,
    pub max_width: u16,
    pub char_set: u16,
    pub char_code_format: u16,
    pub ascent: u16,
    /// `DX_FONTIMAGE_BIT_…`の値。0が1ビット、1が4ビット、2が8ビット。
    pub bit_depth: u8,
    pub chars: Vec<DataChar>,
    pub kerning: Vec<(u32, u32, i32)>,
}

impl Default for DataFont {
    fn default() -> Self {
        Self {
            version: 1,
            name: "試験用 Font".into(),
            thickness: 7,
            size: 10,
            height: 13,
            add_height: 5,
            italic: 0,
            max_width: 11,
            char_set: 1,
            char_code_format: 932,
            ascent: 8,
            bit_depth: 0,
            chars: Vec::new(),
            kerning: Vec::new(),
        }
    }
}

/// 画像の書き方。
#[derive(Debug, Clone, Copy, Default)]
pub struct Layout {
    pub compresses_images: bool,
    /// 行の後ろに置く、使わないバイトの数。
    pub row_padding: usize,
    /// ヘッダーと画像の間に置く、使わないバイトの数。
    pub gap: usize,
}

/// `DXA_Encode`の形式で、一致を1つも使わずに書く。
pub fn encode(data: &[u8]) -> Vec<u8> {
    const KEY: u8 = 0xa5;
    let mut body = Vec::new();
    for byte in data {
        body.push(*byte);
        if *byte == KEY {
            body.push(KEY);
        }
    }
    let mut encoded = (data.len() as u32).to_le_bytes().to_vec();
    encoded.extend((body.len() as u32 + 9).to_le_bytes());
    encoded.push(KEY);
    encoded.extend(body);
    encoded
}

/// `DXA_Encode`の形式のデータを展開する。
pub fn decode(data: &[u8]) -> Vec<u8> {
    let size = u32_at(data, 0) as usize;
    let encoded_size = u32_at(data, 4) as usize;
    let key = data[8];
    let mut bytes = data[9..encoded_size].iter().map(|byte| usize::from(*byte));
    let mut decoded = Vec::new();
    while let Some(byte) = bytes.next() {
        if byte != usize::from(key) {
            decoded.push(byte as u8);
            continue;
        }
        let code = bytes.next().unwrap();
        if code == usize::from(key) {
            decoded.push(key);
            continue;
        }
        // キーコードより大きい値は、1つずらしてある。
        let code = code - usize::from(code > usize::from(key));
        let mut length = code >> 3;
        if code & 4 != 0 {
            length |= bytes.next().unwrap() << 5;
        }
        let mut distance = bytes.next().unwrap();
        for i in 1..=code & 3 {
            distance |= bytes.next().unwrap() << (8 * i);
        }
        for _ in 0..length + 4 {
            decoded.push(decoded[decoded.len() - distance - 1]);
        }
    }
    assert_eq!(decoded.len(), size);
    decoded
}

pub fn u16_at(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(data[offset..offset + 2].try_into().unwrap())
}

pub fn u32_at(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}

/// 圧縮しないヘッダーの長さ。
pub const HEADER: usize = 24;
/// フォントの名前の長さ。
const NAME: usize = 256;

/// `FONTDATAFILEPRESSHEADER`の長さ。版によって違う。
pub fn press_header_size(version: u16) -> usize {
    NAME + if version == 0 { 20 } else { 64 } + 4 + 64
}

fn row_bytes(bit_depth: u8, width: usize) -> usize {
    match bit_depth {
        0 => width.div_ceil(8),
        1 => width.div_ceil(2),
        _ => width,
    }
}

impl DataFont {
    pub fn build(&self) -> Vec<u8> {
        self.build_with(Layout::default())
    }

    pub fn build_with(&self, layout: Layout) -> Vec<u8> {
        let (table, images) = self.parts(layout);
        self.join(&table, &images, layout.gap)
    }

    /// 圧縮する前の表と、画像。
    pub fn parts(&self, layout: Layout) -> (Vec<u8>, Vec<u8>) {
        let mut table: Vec<u8> = self
            .name
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        table.resize(NAME, 0);
        for value in [self.thickness, self.size, self.height, self.add_height] {
            table.extend(value.to_le_bytes());
        }
        table.extend([self.italic, 0xee]);
        for value in [
            self.max_width,
            self.char_set,
            self.char_code_format,
            self.ascent,
            0xeeee,
        ] {
            table.extend(value.to_le_bytes());
        }
        if self.version > 0 {
            table.extend((self.kerning.len() as u32).to_le_bytes());
            table.extend([0xee; 40]);
        }
        table.extend([self.bit_depth, 0xee, 0xee, 0xee]);
        table.extend([0xee; 64]);
        assert_eq!(table.len(), press_header_size(self.version));

        let mut images = Vec::new();
        for ch in &self.chars {
            let width = usize::from(ch.width);
            let pitch = row_bytes(self.bit_depth, width) + layout.row_padding;
            let mut image = vec![0; pitch * usize::from(ch.height)];
            for (i, level) in ch.levels.iter().enumerate() {
                let (x, row) = (i % width, i / width * pitch);
                match self.bit_depth {
                    0 => image[row + x / 8] |= level << (7 - x % 8),
                    1 if x % 2 == 0 => image[row + x / 2] |= level << 4,
                    1 => image[row + x / 2] |= level,
                    _ => image[row + x] = *level,
                }
            }
            for row in image.chunks_exact_mut(pitch.max(1)) {
                row[pitch - layout.row_padding..].fill(0xff);
            }
            let start = images.len() as u32;
            images.extend(if layout.compresses_images {
                encode(&image)
            } else {
                image
            });
            table.extend(ch.code.to_le_bytes());
            table.extend([u8::from(layout.compresses_images), 0xee]);
            for value in [ch.x, ch.y, ch.advance] {
                table.extend(value.to_le_bytes());
            }
            table.extend(ch.width.to_le_bytes());
            table.extend(ch.height.to_le_bytes());
            table.extend(start.to_le_bytes());
            table.extend((pitch as u32).to_le_bytes());
            table.extend([0xee; 8]);
        }
        for (first, second, amount) in &self.kerning {
            table.extend(first.to_le_bytes());
            table.extend(second.to_le_bytes());
            table.extend(amount.to_le_bytes());
            table.extend([0xee; 4]);
        }
        (table, images)
    }

    /// 表を圧縮し、ヘッダーと画像をつなぐ。
    pub fn join(&self, table: &[u8], images: &[u8], gap: usize) -> Vec<u8> {
        let table = encode(table);
        let mut file = b"FNTF".to_vec();
        file.extend(self.version.to_le_bytes());
        file.extend([0xee; 2]);
        let ex_num = self.chars.iter().filter(|ch| ch.code > 0xffff).count();
        for value in [HEADER + table.len() + gap, 0, self.chars.len(), ex_num] {
            file.extend((value as u32).to_le_bytes());
        }
        file.extend(table);
        file.resize(file.len() + gap, 0xee);
        file.extend(images);
        file
    }

    /// ファイルを読み、決まった値の項目も確かめる。文字ごとの画像の場所(位置と、圧縮しているか)も返す。
    pub fn parse(file: &[u8]) -> (Self, Vec<(u32, bool)>) {
        assert_eq!(&file[..4], b"FNTF");
        let version = u16_at(file, 4);
        assert_eq!(u16_at(file, 6), 0);
        let [image_start, max_image_bytes, char_num, char_ex_num] =
            [8, 12, 16, 20].map(|offset| u32_at(file, offset) as usize);
        assert_eq!(image_start, HEADER + u32_at(file, HEADER + 4) as usize);
        let table = decode(&file[HEADER..]);
        let info = NAME;
        let name: Vec<u16> = (0..NAME / 2)
            .map(|i| u16_at(&table, i * 2))
            .take_while(|unit| *unit != 0)
            .collect();
        let kerning_num = u32_at(&table, info + 20) as usize;
        let bit_depth = table[info + 64];
        let mut offset = press_header_size(version);
        let mut chars = Vec::new();
        let mut places = Vec::new();
        let mut largest = 0;
        for _ in 0..char_num {
            let entry = &table[offset..offset + 32];
            offset += 32;
            let signed = |offset| u16_at(entry, offset).cast_signed();
            let (width, height) = (u16_at(entry, 12), u16_at(entry, 14));
            let address = u32_at(entry, 16);
            let pitch = u32_at(entry, 20) as usize;
            assert_eq!(pitch, row_bytes(bit_depth, width.into()));
            let size = pitch * usize::from(height);
            largest = largest.max(size);
            let data = &file[image_start + address as usize..];
            let is_compressed = match entry[4] {
                0 => false,
                1 => true,
                value => panic!("Press: {value}"),
            };
            let image = if is_compressed {
                assert!((u32_at(data, 4) as usize) < size, "圧縮して大きくなった");
                decode(data)
            } else {
                data[..size].to_vec()
            };
            assert_eq!(image.len(), size);
            assert_eq!(entry[5], 0);
            assert_eq!(entry[24..], [0; 8]);
            let mut levels = Vec::new();
            for y in 0..usize::from(height) {
                for x in 0..usize::from(width) {
                    levels.push(match bit_depth {
                        0 => image[y * pitch + x / 8] >> (7 - x % 8) & 1,
                        1 if x % 2 == 0 => image[y * pitch + x / 2] >> 4,
                        1 => image[y * pitch + x / 2] & 0xf,
                        _ => image[y * pitch + x],
                    });
                }
            }
            chars.push(DataChar {
                code: u32_at(entry, 0),
                x: signed(6),
                y: signed(8),
                advance: signed(10),
                width,
                height,
                levels,
            });
            places.push((address, is_compressed));
        }
        assert_eq!(max_image_bytes, largest);
        assert_eq!(
            char_ex_num,
            chars.iter().filter(|ch| ch.code > 0xffff).count()
        );
        let kerning = (0..kerning_num)
            .map(|i| {
                let pair = &table[offset + i * 16..][..16];
                assert_eq!(u32_at(pair, 12), 0);
                let amount = u32_at(pair, 8).cast_signed();
                (u32_at(pair, 0), u32_at(pair, 4), amount)
            })
            .collect();
        assert_eq!(table.len(), offset + kerning_num * 16);
        let font = Self {
            version,
            name: String::from_utf16(&name).unwrap(),
            thickness: u16_at(&table, info),
            size: u16_at(&table, info + 2),
            height: u16_at(&table, info + 4),
            add_height: u16_at(&table, info + 6),
            italic: table[info + 8],
            max_width: u16_at(&table, info + 10),
            char_set: u16_at(&table, info + 12),
            char_code_format: u16_at(&table, info + 14),
            ascent: u16_at(&table, info + 16),
            bit_depth,
            chars,
            kerning,
        };
        (font, places)
    }
}
