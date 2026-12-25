//! 標準MIDIファイル(SMF)の読み取り。

use std::time::Duration;

use super::MidiError;

/// 4分音符の長さ(マイクロ秒)の既定値。1分間に120拍。
const DEFAULT_TEMPO: u32 = 500_000;

const fn invalid(reason: &'static str) -> MidiError {
    MidiError::Invalid { reason }
}

/// 標準MIDIファイルの内容です。
///
/// すべてのトラックのメッセージを、演奏を始めてからの時刻の順に並べて持ちます。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiSong {
    pub(super) events: Vec<Event>,
    /// 曲の長さ(ナノ秒)。
    pub(super) length: u64,
}

/// 音源に送るメッセージ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Event {
    /// 曲の始めからの時刻(ナノ秒)。
    pub(super) time: u64,
    pub(super) message: Message,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Message {
    /// チャンネルのメッセージ。2つ目の値は、使うバイト数。
    Channel([u8; 3], u8),
    /// 0xF0から0xF7まで。
    SysEx(Box<[u8]>),
}

impl Message {
    pub(super) fn bytes(&self) -> &[u8] {
        match self {
            Self::Channel(bytes, len) => &bytes[..usize::from(*len)],
            Self::SysEx(bytes) => bytes,
        }
    }
}

/// 時刻をティックで表した、トラックの内容。
struct RawEvent {
    tick: u64,
    /// ファイルに書かれた順。同じ時刻のメッセージの順序を保つために使う。
    order: usize,
    data: RawData,
}

enum RawData {
    Message(Message),
    /// 4分音符の長さ(マイクロ秒)。
    Tempo(u32),
}

/// 1ティックの長さ。`unit * multiplier / divisor`ナノ秒とする。
///
/// 端数がたまらないように、`unit`の合計を求めてから割る。
struct TickLength {
    unit: u32,
    multiplier: u128,
    divisor: u128,
    /// テンポで`unit`が変わるか。
    is_tempo_based: bool,
}

impl TickLength {
    fn new(division: u16) -> Result<Self, MidiError> {
        let [high, low] = division.to_be_bytes();
        if division & 0x8000 == 0 {
            if division == 0 {
                return Err(invalid("時間の単位が0です"));
            }
            return Ok(Self {
                unit: DEFAULT_TEMPO,
                multiplier: 1000,
                divisor: u128::from(division),
                is_tempo_based: true,
            });
        }
        if low == 0 {
            return Err(invalid("時間の単位が0です"));
        }
        // 上位は、1秒のフレーム数を負の数で表す。29は、30/1.001フレームを表す。
        let (unit, frames) = match high.wrapping_neg() {
            frames @ (24 | 25 | 30) => (1, u128::from(frames)),
            29 => (1001, 30_000),
            _ => return Err(invalid("時間の単位が不正です")),
        };
        Ok(Self {
            unit,
            multiplier: 1_000_000_000,
            divisor: frames * u128::from(low),
            is_tempo_based: false,
        })
    }
}

impl MidiSong {
    /// [`Self::is_midi`]で判定するために必要なバイト数です。
    pub const SIGNATURE_LEN: usize = 12;

    /// 先頭の内容から、標準MIDIファイルか、それを包んだRIFFファイル(RMID)かを判定します。
    pub fn is_midi(header: &[u8]) -> bool {
        header.starts_with(b"MThd") || is_rmid(header)
    }

    /// 標準MIDIファイルか、それを包んだRIFFファイルの内容を読みます。
    ///
    /// 形式0と1に対応します。歌詞などの、演奏に影響しない情報は捨てます。エスケープ(0xF7)で書かれた、
    /// システムエクスクルーシブメッセージの続きではないデータも捨てます。
    ///
    /// # Errors
    ///
    /// 内容が壊れているとき、対応していない形式のとき、メモリが足りないときに、[`MidiError`]を返します。
    pub fn parse(bytes: &[u8]) -> Result<Self, MidiError> {
        let mut reader = Reader(if is_rmid(bytes) {
            rmid_data(&bytes[12..])?
        } else {
            bytes
        });
        let (id, header) = reader.chunk(u32::from_be_bytes)?;
        if id != b"MThd" {
            return Err(invalid("ヘッダーがありません"));
        }
        let mut header = Reader(header);
        let format = header.u16()?;
        let tracks = header.u16()?;
        let mut tick_length = TickLength::new(header.u16()?)?;
        if format > 1 {
            return Err(MidiError::UnsupportedFormat { format });
        }

        let mut events = Vec::new();
        let mut end = 0;
        for _ in 0..tracks {
            let track = loop {
                // 知らない種類のチャンクは、仕様に従って読み飛ばす。
                if let (b"MTrk", track) = reader.chunk(u32::from_be_bytes)? {
                    break track;
                }
            };
            end = end.max(read_track(track, &mut events)?);
        }
        events.sort_unstable_by_key(|event| (event.tick, event.order));
        Self::new(events, end, &mut tick_length)
    }

    /// 時刻をティックからナノ秒に変える。
    fn new(raw: Vec<RawEvent>, end: u64, length: &mut TickLength) -> Result<Self, MidiError> {
        let mut last = 0;
        let mut elapsed = 0_u128;
        let mut time_at = |tick: u64, length: &TickLength| {
            elapsed += u128::from(tick - last) * u128::from(length.unit);
            last = tick;
            u64::try_from(elapsed * length.multiplier / length.divisor).unwrap_or(u64::MAX)
        };
        let mut events = Vec::new();
        events
            .try_reserve_exact(raw.len())
            .map_err(|_| MidiError::OutOfMemory)?;
        for event in raw {
            let time = time_at(event.tick, length);
            match event.data {
                RawData::Message(message) => events.push(Event { time, message }),
                RawData::Tempo(tempo) if length.is_tempo_based => length.unit = tempo,
                RawData::Tempo(_) => {}
            }
        }
        Ok(Self {
            events,
            length: time_at(end, length),
        })
    }

    /// 曲の長さを返します。最も長いトラックの終わりまでの時間です。
    pub fn length(&self) -> Duration {
        Duration::from_nanos(self.length)
    }
}

fn is_rmid(bytes: &[u8]) -> bool {
    bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"RMID")
}

/// RIFFの中から、標準MIDIファイルの内容を探す。
fn rmid_data(chunks: &[u8]) -> Result<&[u8], MidiError> {
    let mut reader = Reader(chunks);
    loop {
        let (id, data) = reader.chunk(u32::from_le_bytes)?;
        if id == b"data" {
            return Ok(data);
        }
        if data.len() % 2 == 1 {
            reader.u8()?;
        }
    }
}

/// トラックを読み、終わりの時刻(ティック)を返す。
fn read_track(track: &[u8], events: &mut Vec<RawEvent>) -> Result<u64, MidiError> {
    let mut reader = Reader(track);
    let mut tick = 0_u64;
    // 直前のチャンネルのメッセージの種類。省略されていれば、これを使う。
    let mut running = None;
    // 分けて書かれた、途中までのシステムエクスクルーシブメッセージ。
    let mut sys_ex: Option<Vec<u8>> = None;
    // 終わりの印がないトラックは、チャンクの終わりまでとする。
    while !reader.0.is_empty() {
        tick = tick.saturating_add(u64::from(reader.variable()?));
        let first = reader.u8()?;
        let data = match first {
            0xFF => {
                (running, sys_ex) = (None, None);
                let kind = reader.u8()?;
                let len = reader.variable()?;
                let data = reader.take(len as usize)?;
                match (kind, data) {
                    (0x2F, _) => break,
                    // 将来の仕様で長くなっても、余りを読み飛ばす。
                    (0x51, &[a, b, c, ..]) => match u32::from_be_bytes([0, a, b, c]) {
                        0 => return Err(invalid("テンポが0です")),
                        tempo => RawData::Tempo(tempo),
                    },
                    (0x51, _) => return Err(invalid("テンポが短すぎます")),
                    _ => continue,
                }
            }
            0xF0 | 0xF7 => {
                running = None;
                let len = reader.variable()?;
                let data = reader.take(len as usize)?;
                let mut message = match (first, sys_ex.take()) {
                    (0xF0, _) => vec![0xF0],
                    (_, Some(message)) => message,
                    (_, None) => continue,
                };
                let is_end = data.last() == Some(&0xF7);
                let body = &data[..data.len() - usize::from(is_end)];
                if !body.is_ascii() {
                    return Err(invalid(
                        "システムエクスクルーシブメッセージの値が範囲の外です",
                    ));
                }
                message
                    .try_reserve(data.len())
                    .map_err(|_| MidiError::OutOfMemory)?;
                message.extend_from_slice(data);
                if !is_end {
                    sys_ex = Some(message);
                    continue;
                }
                RawData::Message(Message::SysEx(message.into()))
            }
            0xF1..=0xFE => return Err(invalid("使えない種類のメッセージがあります")),
            _ => {
                sys_ex = None;
                let (status, value) = if first < 0x80 {
                    let status = running.ok_or(invalid("メッセージの種類がありません"))?;
                    (status, first)
                } else {
                    (first, reader.data()?)
                };
                running = Some(status);
                RawData::Message(match status & 0xF0 {
                    0xC0 | 0xD0 => Message::Channel([status, value, 0], 2),
                    _ => Message::Channel([status, value, reader.data()?], 3),
                })
            }
        };
        let order = events.len();
        events.try_reserve(1).map_err(|_| MidiError::OutOfMemory)?;
        events.push(RawEvent { tick, order, data });
    }
    Ok(tick)
}

/// 残りのデータ。
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], MidiError> {
        let (data, rest) = self
            .0
            .split_at_checked(len)
            .ok_or(invalid("データが途中で終わっています"))?;
        self.0 = rest;
        Ok(data)
    }

    fn array<const N: usize>(&mut self) -> Result<&'a [u8; N], MidiError> {
        let (data, rest) = self
            .0
            .split_first_chunk()
            .ok_or(invalid("データが途中で終わっています"))?;
        self.0 = rest;
        Ok(data)
    }

    fn u8(&mut self) -> Result<u8, MidiError> {
        Ok(self.array::<1>()?[0])
    }

    fn u16(&mut self) -> Result<u16, MidiError> {
        self.array().copied().map(u16::from_be_bytes)
    }

    /// メッセージの値。0から127まで。
    fn data(&mut self) -> Result<u8, MidiError> {
        match self.u8()? {
            value @ 0..0x80 => Ok(value),
            _ => Err(invalid("メッセージの値が範囲の外です")),
        }
    }

    /// 可変長の数。最大で4バイト。
    fn variable(&mut self) -> Result<u32, MidiError> {
        let mut value = 0;
        for _ in 0..4 {
            let byte = self.u8()?;
            value = value << 7 | u32::from(byte & 0x7F);
            if byte < 0x80 {
                return Ok(value);
            }
        }
        Err(invalid("可変長の数が長すぎます"))
    }

    /// チャンクの種類と内容。
    fn chunk(&mut self, len: fn([u8; 4]) -> u32) -> Result<(&'a [u8; 4], &'a [u8]), MidiError> {
        let id = self.array()?;
        let len = len(*self.array()?);
        let len = usize::try_from(len).map_err(|_| invalid("チャンクが長すぎます"))?;
        Ok((id, self.take(len)?))
    }
}

#[cfg(test)]
pub(super) mod tests;
