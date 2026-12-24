use std::iter;

use super::hash_crc32;

/// 鍵文字列のうち、使う長さ(バイト)。書庫を作る側も、これより後を無視する。
const MAX_KEY_STRING_LENGTH: usize = 63;
/// 鍵文字列の指定がないときの値。短い文字列を補うときにも使う。
const DEFAULT_KEY_STRING: &[u8] = b"DXBDXARC";
/// ファイルごとの鍵の元になる文字列の、長さの上限(バイト)。原典のバッファの大きさによる。
const MAX_SOURCE_LENGTH: usize = 2048 - 8;

/// 書庫の鍵文字列。
#[derive(Clone, PartialEq, Eq)]
pub(super) struct KeyString(Vec<u8>);

impl Default for KeyString {
    fn default() -> Self {
        Self(DEFAULT_KEY_STRING.to_vec())
    }
}

impl KeyString {
    pub(super) fn new(mut bytes: Vec<u8>) -> Self {
        bytes.truncate(MAX_KEY_STRING_LENGTH);
        Self(bytes)
    }

    /// ヘッダーと情報テーブルの鍵。
    pub(super) fn archive_key(&self) -> Key {
        Key::new(&self.0)
    }

    /// ファイルごとの鍵。
    ///
    /// `names`は、ファイル名、そのフォルダー名、さらに上のフォルダー名と続く、大文字の名前。
    /// `unit`は、名前の文字コードの単位の大きさ。
    pub(super) fn file_key<'a>(
        &self,
        names: impl IntoIterator<Item = &'a [u8]>,
        unit: usize,
    ) -> Key {
        let mut source = self.0.clone();
        // 原典は、終端の文字が入る大きさを残して、単位ごとに打ち切る。
        let limit = source.len() + (MAX_SOURCE_LENGTH - source.len() - unit).next_multiple_of(unit);
        for name in names {
            source.extend_from_slice(name);
        }
        source.truncate(limit);
        Key::new(&source)
    }
}

/// データに排他的論理和で重ねる鍵。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Key([u8; 7]);

impl Key {
    fn new(source: &[u8]) -> Self {
        if source.len() < 4 {
            // 原典はヌル文字で終わる文字列として扱うため、UTF-16などの名前は途中で終わる。
            let padded: Vec<u8> = iter::chain(source, DEFAULT_KEY_STRING)
                .copied()
                .take_while(|&byte| byte != 0)
                .collect();
            return Self::hash(&padded);
        }
        Self::hash(source)
    }

    fn hash(source: &[u8]) -> Self {
        let half = |start| {
            let bytes: Vec<u8> = source.iter().skip(start).step_by(2).copied().collect();
            hash_crc32(bytes).to_le_bytes()
        };
        let [a, b, c, d] = half(0);
        let [e, f, g, _] = half(1);
        Self([a, b, c, d, e, f, g])
    }

    /// 暗号化したデータを元に戻す。`position`は、鍵の始まりから数えた`data`の位置。
    pub(super) fn apply(self, data: &mut [u8], position: u64) {
        let mut key = self.0;
        key.rotate_left((position % 7) as usize);
        for chunk in data.chunks_mut(key.len()) {
            for (byte, key) in chunk.iter_mut().zip(key) {
                *byte ^= key;
            }
        }
    }
}
