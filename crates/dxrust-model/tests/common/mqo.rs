//! MQOファイルとMQOZファイルの内容を、形式の仕様から直接組み立てる道具です。
#![allow(dead_code)]

use std::io::Write;

use flate2::{Compression, write::DeflateEncoder};

/// `body`の前に、テキスト形式の見出しを付けたファイル。
pub fn file(body: &str) -> Vec<u8> {
    format!("Metasequoia Document\r\nFormat Text Ver 1.0\r\n\r\n{body}\r\nEof\r\n").into_bytes()
}

/// `num`個の`items`を、`name num { ... }`の形に並べる。
pub fn chunk(name: &str, items: &[&str]) -> String {
    format!(
        "{name} {} {{\r\n{}\r\n}}\r\n",
        items.len(),
        items.join("\r\n")
    )
}

/// 名前と、項目を並べた`body`を持つオブジェクト。
pub fn object(name: &str, body: &str) -> String {
    format!("Object \"{name}\" {{\r\n{body}\r\n}}\r\n")
}

/// ZIPに入れるファイル。
pub struct ZipFile<'a> {
    pub name: &'a str,
    pub content: &'a [u8],
    /// 圧縮の方法。0は無圧縮、8はDeflate。ほかの値では、内容を圧縮せずに、値だけを記録する。
    pub method: u16,
    pub flags: u16,
}

impl<'a> ZipFile<'a> {
    pub fn new(name: &'a str, content: &'a [u8]) -> Self {
        Self {
            name,
            content,
            method: 8,
            flags: 0,
        }
    }
}

/// ZIPの仕様にある、CRC-32。
fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ if crc & 1 == 0 { 0 } else { 0xedb8_8320 }
        })
    })
}

/// `files`を入れ、末尾に`comment`を付けたZIP。
///
/// 見出しには、一覧にない5バイトの追加の情報を付ける。一覧には、3バイトの追加の情報と、4バイトのコメントを付ける。
/// `flags`の3ビット目が1なら、見出しの大きさと検査の値を0にして、内容の後に書く。
pub fn zip(files: &[ZipFile], comment: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for file in files {
        let offset = out.len() as u32;
        let data = if file.method == 8 {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
            encoder.write_all(file.content).unwrap();
            encoder.finish().unwrap()
        } else {
            file.content.to_vec()
        };
        let sizes = [
            crc32(file.content),
            data.len() as u32,
            file.content.len() as u32,
        ];
        let sizes = sizes.map(u32::to_le_bytes);
        let is_stream = file.flags & 8 != 0;
        // 必要な版、フラグ、方法、時刻、日付。
        let common = [20, file.flags, file.method, 0, 0].map(u16::to_le_bytes);
        let name_len = (file.name.len() as u16).to_le_bytes();

        out.extend(b"PK\x03\x04");
        out.extend(common.as_flattened());
        out.extend(if is_stream { [[0; 4]; 3] } else { sizes }.as_flattened());
        out.extend(name_len);
        out.extend(5_u16.to_le_bytes());
        out.extend(file.name.as_bytes());
        out.extend(b"extra");
        out.extend(&data);
        if is_stream {
            out.extend(b"PK\x07\x08");
            out.extend(sizes.as_flattened());
        }

        directory.extend(b"PK\x01\x02");
        directory.extend(20_u16.to_le_bytes());
        directory.extend(common.as_flattened());
        directory.extend(sizes.as_flattened());
        directory.extend(name_len);
        // 追加の情報、コメント、ディスクの番号、内部の属性。
        directory.extend([3_u16, 4, 0, 0].map(u16::to_le_bytes).as_flattened());
        directory.extend([0, offset].map(u32::to_le_bytes).as_flattened());
        directory.extend(file.name.as_bytes());
        directory.extend(b"extmemo");
    }
    let num = files.len() as u16;
    let offset = out.len() as u32;
    let size = directory.len() as u32;
    out.extend(directory);
    out.extend(b"PK\x05\x06");
    out.extend([0, 0, num, num].map(u16::to_le_bytes).as_flattened());
    out.extend([size, offset].map(u32::to_le_bytes).as_flattened());
    out.extend((comment.len() as u16).to_le_bytes());
    out.extend(comment);
    out
}
