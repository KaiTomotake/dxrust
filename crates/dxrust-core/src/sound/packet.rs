//! 先頭から順にしか復号できない音を、任意の位置から読む処理。

use std::io;

use super::{loop_area::LoopArea, pcm::PcmSound, stream::SampleDecoder, wav::read_error};
use crate::{SoundDataError, SoundFormat};

/// 圧縮した音を、順に復号する処理です。OSのコーデックなどに使います。
///
/// 同じ位置の標本は、どこから復号を始めても、同じ値でなければなりません。
pub trait PacketDecoder: Send {
    /// 復号した音の形式を返します。途中で変えることはできません。
    fn format(&self) -> SoundFormat;

    /// `position`か、それより前の位置に移り、移った位置をサンプル数で返します。
    ///
    /// 作った直後と、ほかの関数が失敗した後には、必ず最初に呼ばれます。
    ///
    /// # Errors
    ///
    /// 読めないときは、その原因。
    fn seek(&mut self, position: u64) -> Result<u64, SoundDataError>;

    /// 続きの標本を復号して、`bytes`の後ろに加えます。終わりに達していれば、何も加えずに`false`を返します。
    ///
    /// 加えるデータは、標本の組の境界で終わるようにします。
    ///
    /// # Errors
    ///
    /// 読めないときは、その原因。
    fn read(&mut self, bytes: &mut Vec<u8>) -> Result<bool, SoundDataError>;

    /// 復号に使う資源を手放します。続けて使うときは、先に[`Self::seek`]が呼ばれます。
    ///
    /// 作ったスレッドでしか解放できない資源は、別のスレッドに渡す前に、ここで解放します。
    fn close(&mut self) {}
}

impl<D: PacketDecoder + ?Sized> PacketDecoder for Box<D> {
    fn format(&self) -> SoundFormat {
        (**self).format()
    }

    fn seek(&mut self, position: u64) -> Result<u64, SoundDataError> {
        (**self).seek(position)
    }

    fn read(&mut self, bytes: &mut Vec<u8>) -> Result<bool, SoundDataError> {
        (**self).read(bytes)
    }

    fn close(&mut self) {
        (**self).close();
    }
}

/// すべてを復号して、メモリに置きます。`loop_area`は、ファイルに書かれたループ範囲です。
///
/// # Errors
///
/// - 復号できないときは、`decoder`が返した原因。
/// - 形式を扱えないときは[`SoundDataError::UnsupportedFormat`]。
/// - メモリを確保できないときは[`SoundDataError::OutOfMemory`]。
pub fn read_packets(
    mut decoder: impl PacketDecoder,
    loop_area: Option<LoopArea>,
) -> Result<PcmSound, SoundDataError> {
    // 復号する処理が、不正な形式で計算をしないように、先に確かめる。
    decoder.format().validate()?;
    let mut data = Vec::new();
    let mut packet = Vec::new();
    decoder.seek(0)?;
    while decoder.read(&mut packet)? {
        data.try_reserve(packet.len())
            .map_err(|_| SoundDataError::OutOfMemory)?;
        data.append(&mut packet);
    }
    let sound = PcmSound::new(decoder.format(), data)?;
    Ok(match loop_area {
        Some(area) => sound.with_loop_area(area),
        None => sound,
    })
}

/// [`PacketDecoder`]の音を、少しずつ読みます。[`StreamParts::add`](crate::StreamParts::add)に渡します。
///
/// 前の位置に戻るときは、[`PacketDecoder::seek`]で戻れる位置から、目的の位置まで復号し直します。
pub struct PacketSound<D> {
    decoder: D,
    format: SoundFormat,
    total_samples: u64,
    loop_area: Option<LoopArea>,
    /// 最後に復号した標本。
    packet: Vec<u8>,
    /// `packet`の先頭の位置。`None`なら、続きを読む前に、位置を合わせ直す。
    start: Option<u64>,
}

impl<D: PacketDecoder> PacketSound<D> {
    /// 全体を1度復号して長さを調べ、読めるようにします。`loop_area`は、ファイルに書かれたループ範囲です。
    ///
    /// # Errors
    ///
    /// - 復号できないときは、`decoder`が返した原因。
    /// - 形式を扱えないときは[`SoundDataError::UnsupportedFormat`]。
    pub fn new(mut decoder: D, loop_area: Option<LoopArea>) -> Result<Self, SoundDataError> {
        let format = decoder.format();
        format.validate()?;
        let block_align = format.block_align() as u64;
        let mut packet = Vec::new();
        let mut total_samples = 0;
        decoder.seek(0)?;
        while decoder.read(&mut packet)? {
            total_samples += packet.len() as u64 / block_align;
            packet.clear();
        }
        decoder.close();
        Ok(Self {
            decoder,
            format,
            total_samples,
            loop_area: loop_area.and_then(|area| area.fit(total_samples)),
            packet,
            start: None,
        })
    }

    /// ファイルに書かれたループ範囲を返します。[`PcmSound::loop_area`]と同じです。
    pub fn loop_area(&self) -> Option<LoopArea> {
        self.loop_area
    }

    fn fill(&mut self, mut position: u64, mut samples: &mut [f32]) -> Result<(), SoundDataError> {
        let block_align = self.format.block_align();
        let channels = usize::from(self.format.channels);
        let mut start = match self.start.take().filter(|start| *start <= position) {
            Some(start) => start,
            None => {
                self.packet.clear();
                self.decoder.seek(position)?
            }
        };
        while !samples.is_empty() {
            let len = self.packet.len() / block_align;
            let offset = usize::try_from(position.saturating_sub(start)).unwrap_or(usize::MAX);
            if offset >= len {
                start += len as u64;
                self.packet.clear();
                if !self.decoder.read(&mut self.packet)? {
                    // 開いたときに調べた長さより、短くなっている。
                    return Err(read_error(io::ErrorKind::UnexpectedEof.into()));
                }
                continue;
            }
            let count = (len - offset).min(samples.len() / channels);
            let (now, rest) = samples.split_at_mut(count * channels);
            let bytes = &self.packet[offset * block_align..][..count * block_align];
            self.format.sample.decode(bytes, now);
            position += count as u64;
            samples = rest;
        }
        self.start = Some(start);
        Ok(())
    }
}

impl<D: PacketDecoder> SampleDecoder for PacketSound<D> {
    fn format(&self) -> SoundFormat {
        self.format
    }

    fn total_samples(&self) -> u64 {
        self.total_samples
    }

    fn decode(&mut self, position: u64, samples: &mut [f32]) -> Result<(), SoundDataError> {
        // 失敗すると`start`が`None`のまま残り、次は位置を合わせ直す。
        self.fill(position, samples)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SampleFormat;

    /// 値が位置で決まるステレオの音を、3サンプルずつ返す。前後の順序の誤りは、panicにする。
    struct Counter {
        total: u64,
        /// 移れる位置の間隔。
        step: u64,
        position: Option<u64>,
        seeks: Vec<u64>,
        reads: usize,
        closed: usize,
        /// この位置の標本を読むと失敗する。
        fail_at: Option<u64>,
        /// 標本を読むときではなく、`fail_at`に移るときに失敗する。
        fails_at_seek: bool,
    }

    const FAILURE: SoundDataError = SoundDataError::Codec {
        operation: "試験",
        code: 5,
    };

    fn counter(total: u64, step: u64) -> Counter {
        Counter {
            total,
            step,
            position: None,
            seeks: Vec::new(),
            reads: 0,
            closed: 0,
            fail_at: None,
            fails_at_seek: false,
        }
    }

    impl PacketDecoder for Counter {
        fn format(&self) -> SoundFormat {
            SoundFormat::new(8000, 2, SampleFormat::I16)
        }

        fn seek(&mut self, position: u64) -> Result<u64, SoundDataError> {
            let position = position / self.step * self.step;
            self.position = None;
            if self.fails_at_seek && self.fail_at == Some(position) {
                return Err(FAILURE);
            }
            self.seeks.push(position);
            self.position = Some(position);
            Ok(position)
        }

        fn read(&mut self, bytes: &mut Vec<u8>) -> Result<bool, SoundDataError> {
            self.reads += 1;
            let position = self.position.take().expect("先に位置を合わせる");
            let end = (position + 3).min(self.total);
            if self.fail_at.is_some_and(|at| (position..end).contains(&at)) {
                return Err(FAILURE);
            }
            for value in position..end {
                bytes.extend((value as i16).to_le_bytes());
                bytes.extend((-(value as i16)).to_le_bytes());
            }
            self.position = Some(end);
            Ok(position < end)
        }

        fn close(&mut self) {
            self.closed += 1;
            self.position = None;
        }
    }

    fn decode(
        sound: &mut PacketSound<Counter>,
        position: u64,
        count: usize,
    ) -> Result<Vec<i16>, SoundDataError> {
        let mut samples = vec![9.0; count * 2];
        sound.decode(position, &mut samples)?;
        Ok(samples.iter().map(|v| (v * 32768.0) as i16).collect())
    }

    fn expected(range: std::ops::Range<i16>) -> Vec<i16> {
        range.flat_map(|value| [value, -value]).collect()
    }

    #[test]
    fn 長さを調べて資源を手放す() {
        for total in [0, 1, 3, 10] {
            let sound = PacketSound::new(counter(total, 1), None).unwrap();
            assert_eq!(sound.total_samples(), total);
            assert_eq!(sound.format().channels, 2);
            assert_eq!(
                (sound.decoder.closed, &sound.decoder.seeks[..]),
                (1, &[0][..])
            );
        }
    }

    #[test]
    fn どの位置からでも同じ標本を読む() {
        for step in [1, 4, 100] {
            for from in 0..10_u64 {
                for to in from..=10 {
                    let mut sound = PacketSound::new(counter(10, step), None).unwrap();
                    // 前、後ろ、同じ位置からの移動を試す。
                    for start in [0, 9, from] {
                        let count = if start == from { to - from } else { 1 };
                        let end = start + count;
                        assert_eq!(
                            decode(&mut sound, start, count as usize),
                            Ok(expected(start as i16..end as i16)),
                            "{step} {from} {to}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn 箱に入れた処理を呼ぶ() {
        let mut sound = PacketSound::new(Box::new(counter(10, 4)), None).unwrap();
        assert_eq!(sound.format(), counter(0, 1).format());
        assert_eq!((sound.total_samples(), sound.decoder.closed), (10, 1));
        let mut samples = [9.0; 4];
        sound.decode(6, &mut samples).unwrap();
        assert_eq!(
            samples.map(|v| (v * 32768.0) as i16),
            expected(6..8).as_slice()
        );
        assert_eq!(sound.decoder.seeks, [0, 4]);
    }

    #[test]
    fn 先に進むときは復号し直さない() {
        let mut sound = PacketSound::new(counter(30, 1), None).unwrap();
        sound.decoder.seeks.clear();
        sound.decoder.reads = 0;
        for (position, count, seeks, reads) in [
            (4, 2, &[4][..], 1),
            // 最後に復号した標本の中では、読み直さない。
            (4, 3, &[4], 1),
            (7, 1, &[4], 2),
            (20, 2, &[4], 6),
            // 残していない標本に戻るときだけ、位置を合わせ直す。
            (18, 1, &[4, 18], 7),
        ] {
            decode(&mut sound, position, count).unwrap();
            assert_eq!(sound.decoder.seeks, seeks, "{position}");
            assert_eq!(sound.decoder.reads, reads, "{position}");
        }
    }

    #[test]
    fn 失敗した後に位置を合わせ直す() {
        let mut sound = PacketSound::new(counter(10, 100), None).unwrap();
        assert_eq!(decode(&mut sound, 0, 4), Ok(expected(0..4)));
        sound.decoder.fail_at = Some(7);
        assert_eq!(decode(&mut sound, 4, 4), Err(FAILURE));
        assert_eq!(decode(&mut sound, 4, 2), Ok(expected(4..6)));
        assert_eq!(decode(&mut sound, 6, 1), Err(FAILURE));
        sound.decoder.fail_at = None;
        assert_eq!(decode(&mut sound, 6, 4), Ok(expected(6..10)));

        // 短くなったファイル
        sound.decoder.total = 5;
        for _ in 0..2 {
            let Err(SoundDataError::Read { source }) = decode(&mut sound, 3, 4) else {
                panic!("短くなったことに気付かない");
            };
            assert_eq!(source.kind(), io::ErrorKind::UnexpectedEof);
        }
        assert_eq!(decode(&mut sound, 3, 2), Ok(expected(3..5)));
    }

    #[test]
    fn 戻るときに失敗した後も位置を合わせ直す() {
        for fails_at_seek in [false, true] {
            let mut sound = PacketSound::new(counter(100, 1), None).unwrap();
            assert_eq!(decode(&mut sound, 50, 1), Ok(expected(50..51)));
            sound.decoder.fail_at = Some(10);
            sound.decoder.fails_at_seek = fails_at_seek;
            assert_eq!(decode(&mut sound, 10, 1), Err(FAILURE));
            // 失敗する前の位置より後ろでも、位置を合わせ直す。
            assert_eq!(decode(&mut sound, 60, 1), Ok(expected(60..61)));
            assert_eq!(sound.decoder.seeks.last(), Some(&60));
        }
    }

    #[test]
    fn 開くときの失敗を返す() {
        let mut failing = counter(10, 1);
        failing.fail_at = Some(9);
        assert_eq!(PacketSound::new(failing, None).err(), Some(FAILURE));
        let mut failing = counter(10, 1);
        failing.fail_at = Some(9);
        assert_eq!(read_packets(failing, None).err(), Some(FAILURE));
    }

    #[test]
    fn すべてを復号する() {
        let mut sound = read_packets(counter(10, 1), None).unwrap();
        assert_eq!((sound.total_samples(), sound.loop_area()), (10, None));
        assert_eq!(sound.format(), counter(0, 1).format());
        let mut samples = vec![0.0; 20];
        sound.decode(0, &mut samples).unwrap();
        let samples: Vec<_> = samples.iter().map(|v| (v * 32768.0) as i16).collect();
        assert_eq!(samples, expected(0..10));
    }

    #[test]
    fn 扱えない形式を拒否する() {
        struct NineChannels;
        impl PacketDecoder for NineChannels {
            fn format(&self) -> SoundFormat {
                SoundFormat::new(8000, 9, SampleFormat::I16)
            }
            fn seek(&mut self, _: u64) -> Result<u64, SoundDataError> {
                Ok(0)
            }
            fn read(&mut self, _: &mut Vec<u8>) -> Result<bool, SoundDataError> {
                Ok(false)
            }
        }
        let error = SoundDataError::UnsupportedFormat {
            channels: 9,
            samples_per_sec: 8000,
        };
        assert_eq!(
            PacketSound::new(NineChannels, None).err(),
            Some(error.clone())
        );
        assert_eq!(read_packets(NineChannels, None).err(), Some(error));
    }

    #[test]
    fn ループ範囲を音の長さに合わせる() {
        for (area, fitted) in [(2..5, Some(2..5)), (2..99, Some(2..10)), (10..12, None)] {
            let (area, fitted) = (Some(area.into()), fitted.map(LoopArea::from));
            let sound = PacketSound::new(counter(10, 1), area).unwrap();
            assert_eq!(sound.loop_area(), fitted);
            let sound = read_packets(counter(10, 1), area).unwrap();
            assert_eq!(sound.loop_area(), fitted);
        }
    }
}
