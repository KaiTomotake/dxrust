//! DXアーカイブ(`.dxa`)の読み込みです。
//!
//! 書庫をフォルダーに見立てて読む処理は、[`ArchiveStreamFunction`]にあります。

mod container;
mod crc32;
mod error;
mod huffman;
mod key;
mod lz;
mod pattern;
mod stream_function;

use std::io;

pub use crc32::hash_crc32;
pub use error::ArchiveError;
pub use lz::{dxa_decode, dxa_encode};
pub use stream_function::{ArchiveStreamFunction, DxArchivePreLoadTask, DxArchivePriority};

/// `capacity`バイトを確保した、空の`Vec`を作る。
fn new_vec(capacity: u64) -> io::Result<Vec<u8>> {
    let capacity =
        usize::try_from(capacity).map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
    let mut data = vec![];
    data.try_reserve_exact(capacity)?;
    Ok(data)
}

#[cfg(test)]
mod tests;
