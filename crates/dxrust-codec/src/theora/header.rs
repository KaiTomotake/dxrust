//! ヘッダーの共通部分と、識別ヘッダー(仕様の6.1節と6.2節)。

use super::{TheoraError, TheoraInfo, TheoraPixelFormat, bits::BitReader, invalid};

const IDENTIFICATION: u8 = 0x80;
const COMMENT: u8 = 0x81;
const SETUP: u8 = 0x82;

/// 扱う画像の幅と高さの上限。Direct3D 11で作れるテクスチャの大きさと同じ。
const MAX_SIZE: u32 = 16384;

/// パケットがTheoraの識別ヘッダーかを調べる。
pub(super) fn is_identification(packet: &[u8]) -> bool {
    body(packet, IDENTIFICATION).is_ok()
}

/// 映像のパケットかを調べる。空のパケットは、前と同じ画像のフレームを表す。
pub(super) fn is_frame(packet: &[u8]) -> bool {
    packet.first().is_none_or(|kind| kind & 0x80 == 0)
}

/// コメントヘッダーであることだけを確かめる。内容は使わない。
pub(super) fn check_comment(packet: &[u8]) -> Result<(), TheoraError> {
    body(packet, COMMENT).map(|_| ())
}

/// 設定ヘッダーの、種類を表す部分より後を返す。
pub(super) fn setup_body(packet: &[u8]) -> Result<&[u8], TheoraError> {
    body(packet, SETUP)
}

fn body(packet: &[u8], kind: u8) -> Result<&[u8], TheoraError> {
    packet
        .strip_prefix(&[kind])
        .and_then(|packet| packet.strip_prefix(b"theora"))
        .ok_or(invalid("3つのヘッダーが順に並んでいません"))
}

/// 識別ヘッダー。
#[derive(Debug, Clone, Copy)]
pub(super) struct Identification {
    pub info: TheoraInfo,
    /// 符号化した画像の、マクロブロックの列と行の数。
    pub macro_columns: usize,
    pub macro_rows: usize,
    /// 符号化した画像の左下から、表示する範囲の左下までの距離。
    pub offset: [u32; 2],
    /// 位置の情報のうち、キーフレームからのフレームの数を表すビットの数。
    pub granule_shift: u32,
    /// 位置の情報が、最初のフレームを1とする。3.2.0版では、最初のフレームが0になる。
    pub counts_from_one: bool,
}

impl Identification {
    pub fn read(packet: &[u8]) -> Result<Self, TheoraError> {
        let mut bits = BitReader::new(body(packet, IDENTIFICATION)?);
        let version = [bits.read(8), bits.read(8)];
        let revision = bits.read(8);
        let [macro_columns, macro_rows] = [bits.read(16), bits.read(16)];
        let [width, height] = [bits.read(24), bits.read(24)];
        let offset = [bits.read(8), bits.read(8)];
        let [frame_rate_numerator, frame_rate_denominator] = [bits.read(32), bits.read(32)];
        // 画素の縦横比、色空間、ビットレート、品質。復号には使わない。
        for count in [24, 24, 8, 24, 6] {
            bits.read(count);
        }
        let granule_shift = bits.read(5);
        let pixel_format = bits.read(2);
        let reserved = bits.read(3);
        if bits.is_past_end() {
            return Err(invalid("識別ヘッダーが途中で終わっています"));
        }
        if version != [3, 2] {
            return Err(TheoraError::Unsupported {
                reason: "Theoraの版が3.2ではありません",
            });
        }
        let pixel_format = match pixel_format {
            0 => TheoraPixelFormat::Yuv420,
            2 => TheoraPixelFormat::Yuv422,
            3 => TheoraPixelFormat::Yuv444,
            _ => return Err(invalid("画素の形式が不正です")),
        };
        if reserved != 0 {
            return Err(invalid("識別ヘッダーの予約された値が0ではありません"));
        }
        let frame_size = [macro_columns * 16, macro_rows * 16];
        let is_inside =
            |axis: usize, size: u32| size > 0 && offset[axis] + size <= frame_size[axis];
        if !is_inside(0, width) || !is_inside(1, height) {
            return Err(invalid("表示する範囲が、符号化した画像の中にありません"));
        }
        if frame_rate_numerator == 0 || frame_rate_denominator == 0 {
            return Err(invalid("1秒当たりのフレームの数が不正です"));
        }
        if frame_size.iter().any(|&size| size > MAX_SIZE) {
            return Err(TheoraError::Unsupported {
                reason: "画像の幅か高さが16384を超えます",
            });
        }
        Ok(Self {
            info: TheoraInfo {
                width,
                height,
                pixel_format,
                frame_rate_numerator,
                frame_rate_denominator,
            },
            macro_columns: macro_columns as usize,
            macro_rows: macro_rows as usize,
            offset,
            granule_shift,
            counts_from_one: revision > 0,
        })
    }
}

/// 映像のパケットの先頭(仕様の7.1節)。
pub(super) struct FrameHeader {
    /// ほかのフレームを参照しない。
    pub is_intra: bool,
    /// 量子化の番号。使わない残りは0。
    pub quant_indices: [u8; 3],
    pub quant_count: usize,
}

impl FrameHeader {
    /// 復号できないパケットでは`None`を返す。
    pub fn read(bits: &mut BitReader) -> Option<Self> {
        if bits.read_flag() {
            return None;
        }
        let is_intra = !bits.read_flag();
        let mut quant_indices = [bits.read(6) as u8, 0, 0];
        let mut quant_count = 1;
        while quant_count < 3 && bits.read_flag() {
            quant_indices[quant_count] = bits.read(6) as u8;
            quant_count += 1;
        }
        if is_intra && bits.read(3) != 0 {
            return None;
        }
        Some(Self {
            is_intra,
            quant_indices,
            quant_count,
        })
    }
}
