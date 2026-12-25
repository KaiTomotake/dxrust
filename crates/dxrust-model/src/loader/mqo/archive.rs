//! MQOファイルを圧縮した、MQOZファイル。中身はZIP。

use std::io::Read;

use flate2::{Crc, read::DeflateDecoder};

use super::Result;
use crate::ModelError;

pub const ZIP_MAGIC: &[u8] = b"PK\x03\x04";

const DIRECTORY_MAGIC: &[u8] = b"PK\x01\x02";
const END_MAGIC: &[u8] = b"PK\x05\x06";

/// ファイルの一覧の終わりを表す部分の、コメントを除く大きさ。
const END_SIZE: usize = 22;

/// 展開したMQOファイルの大きさの上限。
///
/// 数万分の1に圧縮された小さなファイルで、大量のメモリを使わないようにする。
const TEXT_MAX_SIZE: usize = 1 << 28;

const BROKEN: ModelError = ModelError::corrupted("ZIPの構造が正しくありません");

fn u16_at(bytes: &[u8], offset: usize) -> Result<usize> {
    let bytes = bytes.get(offset..).and_then(<[u8]>::first_chunk);
    bytes.map_or(Err(BROKEN), |&bytes| Ok(u16::from_le_bytes(bytes).into()))
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<usize> {
    let bytes = bytes.get(offset..).and_then(<[u8]>::first_chunk);
    let value = bytes.map_or(Err(BROKEN), |&bytes| Ok(u32::from_le_bytes(bytes)))?;
    usize::try_from(value).map_err(|_| BROKEN)
}

/// ファイルの一覧の1つの項目。
struct Entry {
    flags: usize,
    method: usize,
    crc: usize,
    compressed_size: usize,
    size: usize,
    /// ファイルの内容の前にある、見出しの位置。
    header_offset: usize,
}

/// 名前が`.mqo`で終わる、最初のファイルを探す。
fn find_mqo(zip: &[u8]) -> Result<Option<Entry>> {
    // 終わりの部分の後には、65535バイトまでのコメントがある。
    let search_start = zip.len().saturating_sub(END_SIZE + usize::from(u16::MAX));
    let end = zip[search_start..]
        .windows(END_SIZE)
        .rposition(|bytes| bytes.starts_with(END_MAGIC))
        .ok_or(BROKEN)?;
    let end = &zip[search_start + end..];
    let entry_num = u16_at(end, 10)?;
    let mut rest = zip.get(u32_at(end, 16)?..).ok_or(BROKEN)?;
    for _ in 0..entry_num {
        if !rest.starts_with(DIRECTORY_MAGIC) {
            return Err(BROKEN);
        }
        let name_end = 46 + u16_at(rest, 28)?;
        let name = rest.get(46..name_end).ok_or(BROKEN)?;
        if (name.last_chunk::<4>()).is_some_and(|extension| extension.eq_ignore_ascii_case(b".mqo"))
        {
            return Ok(Some(Entry {
                flags: u16_at(rest, 8)?,
                method: u16_at(rest, 10)?,
                crc: u32_at(rest, 16)?,
                compressed_size: u32_at(rest, 20)?,
                size: u32_at(rest, 24)?,
                header_offset: u32_at(rest, 42)?,
            }));
        }
        let size = name_end + u16_at(rest, 30)? + u16_at(rest, 32)?;
        rest = rest.get(size..).ok_or(BROKEN)?;
    }
    Ok(None)
}

/// ZIPの中の、最初のMQOファイルの内容を展開する。
///
/// # Errors
///
/// MQOファイルが入っていないときは[`ModelError::UnknownFormat`]。
pub fn extract_mqo(zip: &[u8]) -> Result<Vec<u8>> {
    let entry = find_mqo(zip)?.ok_or(ModelError::UnknownFormat)?;
    let unsupported = |reason| Err(ModelError::Unsupported { reason });
    if entry.flags & 1 != 0 {
        return unsupported("暗号化したMQOZファイル");
    }
    if entry.size > TEXT_MAX_SIZE {
        return Err(ModelError::TooLarge {
            reason: "展開したMQOファイルの大きさ",
        });
    }
    let header = zip.get(entry.header_offset..).ok_or(BROKEN)?;
    if !header.starts_with(ZIP_MAGIC) {
        return Err(BROKEN);
    }
    // 見出しの追加の情報は、一覧のものと長さが違うことがある。
    let start = 30 + u16_at(header, 26)? + u16_at(header, 28)?;
    let data = (header.get(start..))
        .and_then(|data| data.get(..entry.compressed_size))
        .ok_or(BROKEN)?;
    let mut text = Vec::new();
    match entry.method {
        0 => text.extend_from_slice(data),
        8 => {
            DeflateDecoder::new(data)
                // 記録された大きさを超えていれば、下の比較で分かる。
                .take(entry.size as u64 + 1)
                .read_to_end(&mut text)
                .map_err(|_| ModelError::corrupted("圧縮したデータを展開できません"))?;
        }
        _ => return unsupported("Deflate以外で圧縮したMQOZファイル"),
    }
    let mut crc = Crc::new();
    crc.update(&text);
    if text.len() != entry.size || crc.sum() as usize != entry.crc {
        return Err(ModelError::corrupted(
            "展開した内容が、ZIPに記録された大きさか検査の値と違います",
        ));
    }
    Ok(text)
}
