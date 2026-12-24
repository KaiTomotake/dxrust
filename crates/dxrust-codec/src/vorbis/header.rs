//! 3つのヘッダー(仕様の4章と5章)。

use dxrust_core::SoundDataError;

use super::{
    OggComment,
    TRUNCATED_SETUP,
    bits::{BitReader, ilog},
    codebook::Codebook,
    floor::Floor,
    invalid,
    residue::Residue,
};

const IDENTIFICATION: u8 = 1;
const COMMENT: u8 = 3;
const SETUP: u8 = 5;

/// パケットがVorbisの識別ヘッダーかを調べる。
pub(super) fn is_identification(packet: &[u8]) -> bool {
    body(packet, IDENTIFICATION).is_ok()
}

/// パケットの種類と、続く`vorbis`の文字を確かめて取り除く。
fn body(packet: &[u8], kind: u8) -> Result<&[u8], SoundDataError> {
    packet
        .strip_prefix(&[kind])
        .and_then(|packet| packet.strip_prefix(b"vorbis"))
        .ok_or(invalid("Vorbisのヘッダーがありません"))
}

/// 識別ヘッダー。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Identification {
    pub channels: u8,
    pub samples_per_sec: u32,
    /// 短いブロックと長いブロックの大きさ。
    pub block_sizes: [usize; 2],
}

impl Identification {
    pub fn read(packet: &[u8]) -> Result<Self, SoundDataError> {
        let mut bits = BitReader::new(body(packet, IDENTIFICATION)?);
        let mut read = |count| {
            bits.read(count)
                .ok_or(invalid("識別ヘッダーが途中で終わっています"))
        };
        if read(32)? != 0 {
            return Err(SoundDataError::UnsupportedOgg {
                reason: "Vorbisの版が新しすぎます",
            });
        }
        let channels = read(8)? as u8;
        let samples_per_sec = read(32)?;
        // ビットレートの上限、公称値、下限。復号には使わない。
        for _ in 0..3 {
            read(32)?;
        }
        let exponents = [read(4)?, read(4)?];
        if read(1)? == 0 {
            return Err(invalid("識別ヘッダーの終わりの印がありません"));
        }
        let [short, long] = exponents;
        if channels == 0 || samples_per_sec == 0 || short < 6 || long < short || long > 13 {
            return Err(invalid("識別ヘッダーの値が不正です"));
        }
        Ok(Self {
            channels,
            samples_per_sec,
            block_sizes: exponents.map(|exponent| 1 << exponent),
        })
    }
}

/// コメントヘッダーを読む。
pub(super) fn read_comments(packet: &[u8]) -> Result<Vec<OggComment>, SoundDataError> {
    const TRUNCATED: SoundDataError = invalid("コメントヘッダーが途中で終わっています");

    /// 長さに続くデータを切り出す。
    fn take<'a>(rest: &mut &'a [u8]) -> Result<&'a [u8], SoundDataError> {
        let len = take_u32(rest)?.try_into().map_err(|_| TRUNCATED)?;
        let (data, next) = rest.split_at_checked(len).ok_or(TRUNCATED)?;
        *rest = next;
        Ok(data)
    }

    fn take_u32(rest: &mut &[u8]) -> Result<u32, SoundDataError> {
        let (&bytes, next) = rest.split_first_chunk().ok_or(TRUNCATED)?;
        *rest = next;
        Ok(u32::from_le_bytes(bytes))
    }

    let mut rest = body(packet, COMMENT)?;
    // 符号化器の名前。
    take(&mut rest)?;
    let count = take_u32(&mut rest)?;
    let mut comments = Vec::new();
    for _ in 0..count {
        let text = String::from_utf8_lossy(take(&mut rest)?);
        let (name, comment) = text.split_once('=').unwrap_or(("", &text));
        comments.push(OggComment {
            name: name.to_owned(),
            comment: comment.to_owned(),
        });
    }
    if rest.first().is_none_or(|flag| flag & 1 == 0) {
        return Err(invalid("コメントヘッダーの終わりの印がありません"));
    }
    Ok(comments)
}

/// 設定ヘッダー。
pub(super) struct Setup {
    pub books: Vec<Codebook>,
    pub floors: Vec<Floor>,
    pub residues: Vec<Residue>,
    pub mappings: Vec<Mapping>,
    pub modes: Modes,
}

/// チャンネルの扱い。
pub(super) struct Mapping {
    /// 大きさと角度の組で表したチャンネルの番号。
    pub couplings: Vec<[usize; 2]>,
    /// チャンネルごとの、`submaps`の番号。
    pub channels: Vec<usize>,
    pub submaps: Vec<Submap>,
}

pub(super) struct Submap {
    pub floor: usize,
    pub residue: usize,
}

/// ブロックの種類の一覧。
#[derive(Clone)]
pub(super) struct Modes(Vec<Mode>);

#[derive(Clone, Copy)]
pub(super) struct Mode {
    pub is_long: bool,
    pub mapping: usize,
}

impl Modes {
    /// 音声パケットの先頭を読み、ブロックの種類を返す。音声パケットとして扱えなければ`None`を返す。
    pub fn read(&self, bits: &mut BitReader) -> Option<Mode> {
        // 音声パケットは0から始まる。
        if bits.flag()? {
            return None;
        }
        let index = bits.read(ilog(self.0.len() as u32 - 1))?;
        let mode = *self.0.get(index as usize)?;
        if mode.is_long {
            // 前後のブロックの長さ。実際の長さから分かるため、値は使わない。
            bits.skip(2)?;
        }
        Some(mode)
    }
}

impl Setup {
    /// `budget`は、展開した表が持てる値の数。使った分を引く。
    pub fn read(
        packet: &[u8],
        header: &Identification,
        budget: &mut usize,
    ) -> Result<Self, SoundDataError> {
        let bits = &mut BitReader::new(body(packet, SETUP)?);
        let read = |bits: &mut BitReader, count| bits.read(count).ok_or(TRUNCATED_SETUP);

        let books = (0..=read(bits, 8)?)
            .map(|_| Codebook::read(bits, budget))
            .collect::<Result<Vec<_>, _>>()?;
        // 将来のための項目で、必ず0。
        for _ in 0..=read(bits, 6)? {
            if read(bits, 16)? != 0 {
                return Err(invalid("時間領域の変換の種類が不正です"));
            }
        }
        let floors = (0..=read(bits, 6)?)
            .map(|_| Floor::read(bits, &books, header.block_sizes, budget))
            .collect::<Result<Vec<_>, _>>()?;
        let residues = (0..=read(bits, 6)?)
            .map(|_| Residue::read(bits, &books))
            .collect::<Result<Vec<_>, _>>()?;
        let mappings = (0..=read(bits, 6)?)
            .map(|_| Mapping::read(bits, header.channels.into(), floors.len(), residues.len()))
            .collect::<Result<Vec<_>, _>>()?;
        let modes = (0..=read(bits, 6)?)
            .map(|_| {
                let is_long = read(bits, 1)? != 0;
                let window = read(bits, 16)?;
                let transform = read(bits, 16)?;
                let mapping = read(bits, 8)? as usize;
                if window != 0 || transform != 0 || mapping >= mappings.len() {
                    return Err(invalid("ブロックの種類が不正です"));
                }
                Ok(Mode { is_long, mapping })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if read(bits, 1)? == 0 {
            return Err(invalid("設定ヘッダーの終わりの印がありません"));
        }
        Ok(Self {
            books,
            floors,
            residues,
            mappings,
            modes: Modes(modes),
        })
    }
}

impl Mapping {
    fn read(
        bits: &mut BitReader,
        channel_count: usize,
        floor_count: usize,
        residue_count: usize,
    ) -> Result<Self, SoundDataError> {
        let mut read = |count| bits.read(count).ok_or(TRUNCATED_SETUP);
        if read(16)? != 0 {
            return Err(invalid("mappingの種類が不正です"));
        }
        let submap_count = if read(1)? != 0 { read(4)? + 1 } else { 1 };
        let mut couplings = Vec::new();
        if read(1)? != 0 {
            let channel_bits = ilog(channel_count as u32 - 1);
            for _ in 0..=read(8)? {
                let pair = [read(channel_bits)? as usize, read(channel_bits)? as usize];
                if pair[0] == pair[1] || pair.iter().any(|&channel| channel >= channel_count) {
                    return Err(invalid("組にするチャンネルが不正です"));
                }
                couplings.push(pair);
            }
        }
        if read(2)? != 0 {
            return Err(invalid("mappingの予約された値が0ではありません"));
        }
        let mut channels = vec![0; channel_count];
        if submap_count > 1 {
            for channel in &mut channels {
                *channel = read(4)? as usize;
                if *channel >= submap_count as usize {
                    return Err(invalid("submapの番号が不正です"));
                }
            }
        }
        let submaps = (0..submap_count)
            .map(|_| {
                // 使わない項目。
                read(8)?;
                let floor = read(8)? as usize;
                let residue = read(8)? as usize;
                if floor >= floor_count || residue >= residue_count {
                    return Err(invalid("submapの設定が不正です"));
                }
                Ok(Submap { floor, residue })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            couplings,
            channels,
            submaps,
        })
    }
}
