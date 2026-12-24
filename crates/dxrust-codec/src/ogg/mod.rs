//! Oggコンテナの読み取り。ページを探し、パケットを組み立てる。
//!
//! 仕様はRFC 3533。中身の形式には依存しない。

mod chain;
mod packet;
mod page;

pub(crate) use chain::ChainScanner;
pub(crate) use packet::PacketAssembler;
pub(crate) use page::{OggPage, PageReader};
