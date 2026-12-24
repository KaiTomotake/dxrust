//! 原典の`DxArchive_.h`にある書式の説明から、書庫を作る。
//!
//! 圧縮はデータを短くしない。どの値も同じ頻度のハフマン圧縮と、一致のないLZ圧縮だけを使う。

use crate::CharCodeFormat;

pub const NONE: u64 = u64::MAX;

pub struct File {
    /// `/`で区切ったパス。
    pub path: &'static str,
    pub data: Vec<u8>,
    pub lz: bool,
    pub huffman: bool,
}

pub struct Builder {
    /// `None`なら、鍵を使わない。
    pub key: Option<&'static [u8]>,
    pub press_table: bool,
    pub huffman_kilobytes: u8,
    pub code_page: u32,
    pub format: CharCodeFormat,
    pub files: Vec<File>,
}

impl Default for Builder {
    fn default() -> Self {
        Self {
            key: None,
            press_table: false,
            huffman_kilobytes: 0xff,
            code_page: 932,
            format: CharCodeFormat::ShiftJis,
            files: vec![],
        }
    }
}

struct Node {
    name: &'static str,
    parent: usize,
    file: Option<usize>,
}

impl Builder {
    pub fn file(mut self, path: &'static str, data: impl Into<Vec<u8>>) -> Self {
        self.files.push(File {
            path,
            data: data.into(),
            lz: false,
            huffman: false,
        });
        self
    }

    /// 直前に加えたファイルの圧縮方法を設定する。
    pub fn press(mut self, lz: bool, huffman: bool) -> Self {
        let file = self.files.last_mut().unwrap();
        (file.lz, file.huffman) = (lz, huffman);
        self
    }

    pub fn build(&self) -> Vec<u8> {
        let nodes = self.nodes();
        let folders: Vec<usize> = (0..nodes.len())
            .filter(|&n| nodes[n].file.is_none())
            .collect();
        let folder_address =
            |node: usize| folders.iter().position(|&folder| folder == node).unwrap() as u64 * 32;

        let mut names = vec![];
        let name_addresses: Vec<u64> = nodes
            .iter()
            .map(|node| {
                let address = names.len() as u64;
                self.push_name(&mut names, node.name);
                address
            })
            .collect();

        let mut data = vec![0; 64];
        let mut entries = vec![];
        for (index, node) in nodes.iter().enumerate() {
            let mut entry = [name_addresses[index], 0x10, 0, 0, 0, 0, 0, NONE, NONE];
            if let Some(file) = node.file.map(|file| &self.files[file]) {
                entry[1] = 0x20;
                entry[5] = data.len() as u64 - 64;
                entry[6] = file.data.len() as u64;
                let mut stored = file.data.clone();
                if file.lz {
                    stored = lz(&stored);
                    entry[7] = stored.len() as u64;
                }
                if file.huffman {
                    let edge = usize::from(self.huffman_kilobytes) * 1024;
                    let mut middle = vec![];
                    if self.huffman_kilobytes != 0xff && stored.len() > edge * 2 {
                        middle = stored.drain(edge..stored.len() - edge).collect();
                    }
                    stored = huffman(&stored);
                    entry[8] = stored.len() as u64;
                    stored.extend(middle);
                }
                if let Some(key) = self.key {
                    let mut source = key.to_vec();
                    let mut node = index;
                    while node != 0 {
                        let upper = nodes[node].name.to_ascii_uppercase();
                        source.extend(self.format.encode(&upper).unwrap());
                        node = nodes[node].parent;
                    }
                    source.truncate(2039);
                    encrypt(&source, &mut stored, file.data.len());
                }
                data.extend(stored);
            } else {
                entry[5] = folder_address(index);
            }
            entries.push(entry);
        }

        // 最上位のフォルダーの後に、フォルダーごとの一覧を並べる。
        let mut order = vec![0];
        let mut directories = vec![];
        for &folder in &folders {
            let first = order.len() as u64 * 72;
            order.extend((1..nodes.len()).filter(|&node| nodes[node].parent == folder));
            let count = order.len() as u64 - first / 72;
            directories.push((folder, count, first));
        }
        let mut table = names;
        let file_table = table.len() as u64;
        for &node in &order {
            push_words(&mut table, &entries[node]);
        }
        let directory_table = table.len() as u64;
        for (folder, count, first) in directories {
            let own = order.iter().position(|&node| node == folder).unwrap() as u64 * 72;
            let parent = match folder {
                0 => NONE,
                _ => folder_address(nodes[folder].parent),
            };
            push_words(&mut table, &[own, parent, count, first]);
        }

        let table_size = table.len() as u32;
        if self.press_table {
            table = huffman(&lz(&table));
        }
        if let Some(key) = self.key {
            encrypt(key, &mut table, 0);
        }
        let mut head = b"DX\x08\0".to_vec();
        head.extend(table_size.to_le_bytes());
        push_words(
            &mut head,
            &[64, data.len() as u64, file_table, directory_table],
        );
        head.extend(self.code_page.to_le_bytes());
        let flags = u32::from(self.key.is_none()) | u32::from(!self.press_table) << 1;
        head.extend(flags.to_le_bytes());
        head.push(self.huffman_kilobytes);
        data[..head.len()].copy_from_slice(&head);
        data.extend(table);
        data
    }

    fn nodes(&self) -> Vec<Node> {
        let mut nodes = vec![Node {
            name: "",
            parent: 0,
            file: None,
        }];
        for (index, file) in self.files.iter().enumerate() {
            let mut parent = 0;
            let mut names = file.path.split('/').peekable();
            while let Some(name) = names.next() {
                let is_file = names.peek().is_none();
                let found = (1..nodes.len()).find(|&node| {
                    let node = &nodes[node];
                    !is_file && node.name == name && node.parent == parent && node.file.is_none()
                });
                parent = found.unwrap_or_else(|| {
                    nodes.push(Node {
                        name,
                        parent,
                        file: is_file.then_some(index),
                    });
                    nodes.len() - 1
                });
            }
        }
        nodes
    }

    fn push_name(&self, names: &mut Vec<u8>, name: &str) {
        let mut upper = self.format.encode(&name.to_ascii_uppercase()).unwrap();
        let mut original = self.format.encode(name).unwrap();
        let parity = upper
            .iter()
            .fold(0_u16, |sum, &byte| sum.wrapping_add(byte.into()));
        // どの文字コードでも、終端のヌル文字が入る大きさにする。
        let size = (upper.len() + 4) / 4 * 4;
        upper.resize(size, 0);
        original.resize(size, 0);
        names.extend((size as u16 / 4).to_le_bytes());
        names.extend(parity.to_le_bytes());
        names.extend(upper);
        names.extend(original);
    }
}

fn push_words(bytes: &mut Vec<u8>, words: &[u64]) {
    bytes.extend(words.iter().flat_map(|word| word.to_le_bytes()));
}

/// 文字列から作った鍵を、`position`から順に重ねる。
fn encrypt(source: &[u8], data: &mut [u8], position: usize) {
    let mut source = source.to_vec();
    if source.len() < 4 {
        source.extend(b"DXBDXARC");
        let end = source.iter().position(|&byte| byte == 0);
        source.truncate(end.unwrap_or(source.len()));
    }
    let half = |parity| {
        let bytes = source.iter().enumerate();
        crc32(
            bytes
                .filter(|(index, _)| index % 2 == parity)
                .map(|(_, &b)| b),
        )
    };
    let key = [half(0).to_le_bytes(), half(1).to_le_bytes()].concat();
    for (index, byte) in data.iter_mut().enumerate() {
        *byte ^= key[(position + index) % 7];
    }
}

/// 表を使わないCRC-32。
fn crc32(bytes: impl Iterator<Item = u8>) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                crc >> 1 ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// 一致を使わないLZ圧縮。
pub fn lz(data: &[u8]) -> Vec<u8> {
    const KEY_CODE: u8 = 0x41;
    let codes: Vec<u8> = data
        .iter()
        .flat_map(|&byte| std::iter::repeat_n(byte, 1 + usize::from(byte == KEY_CODE)))
        .collect();
    let mut result = (data.len() as u32).to_le_bytes().to_vec();
    result.extend((codes.len() as u32 + 9).to_le_bytes());
    result.push(KEY_CODE);
    result.extend(codes);
    result
}

/// すべての値の頻度を1としたハフマン圧縮。
///
/// 木の深さはどこでも8になり、値の上位のビットから順に根から葉へ進む。
/// ビット列は下位のビットから記録するため、値のビットを逆順にしたものになる。
pub fn huffman(data: &[u8]) -> Vec<u8> {
    let mut result = huffman_header(
        data.len() as u64,
        &std::array::from_fn(|index| {
            // 最初の値だけ、0との差が1になる。
            (2, false, u16::from(index == 0))
        }),
    );
    result.extend(data.iter().map(|byte| byte.reverse_bits()));
    result
}

/// ハフマン圧縮のヘッダー。`differences`は、値ごとのビット数、負かどうか、直前の値との差。
pub fn huffman_header(size: u64, differences: &[(u32, bool, u16); 256]) -> Vec<u8> {
    let mut bits = vec![];
    let mut push = |count: u32, value: u64| {
        bits.extend((0..count).rev().map(|bit| (value >> bit & 1) as u8));
    };
    push(6, 63);
    push(64, size);
    push(6, 0);
    push(1, 0);
    for &(count, is_negative, difference) in differences {
        push(3, u64::from(count / 2 - 1));
        push(1, is_negative.into());
        push(count, difference.into());
    }
    bits.chunks(8)
        .map(|bits| (0..8).fold(0, |byte, bit| byte << 1 | bits.get(bit).unwrap_or(&0)))
        .collect()
}
