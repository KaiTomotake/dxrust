use std::io::{self, ErrorKind, Read, Seek, SeekFrom};

const CAPTURE_PATTERN: &[u8] = b"OggS";
/// 区画の表を除いた、ページのヘッダーの大きさ。
const HEADER_SIZE: usize = 27;
/// ヘッダーの中の、CRCの位置。
const CRC_OFFSET: usize = 22;
/// 1回に読む大きさ。ページの最大の大きさより少し大きい。
const READ_SIZE: usize = 64 * 1024 + 4096;

/// 1つのページ。CRCは確認してある。
pub(crate) struct OggPage {
    /// ファイルの中の、ページの始まりの位置。
    pub offset: u64,
    /// 前のページの最後のパケットの続きから始まる。
    pub is_continued: bool,
    /// 論理ストリームの最初のページ。
    pub is_first: bool,
    /// 論理ストリームの最後のページ。
    pub is_last: bool,
    /// このページで終わる最後のパケットの、終わりの位置。単位は中身の形式で決まる。
    /// このページで終わるパケットがなければ`None`。
    pub granule_position: Option<i64>,
    /// 論理ストリームの番号。
    pub serial: u32,
    /// 論理ストリームの中の、ページの番号。
    pub sequence: u32,
    /// 区画の大きさ。255より小さい区画でパケットが終わる。
    pub segments: Vec<u8>,
    pub body: Vec<u8>,
}

/// ページを順に読む。壊れたページと、ページでないデータは読み飛ばす。
pub(crate) struct PageReader<R> {
    source: R,
    buffer: Vec<u8>,
    /// `buffer`のうち、まだ使っていない部分の始まり。
    start: usize,
    /// ファイルの中の、`buffer[start]`の位置。
    offset: u64,
}

impl<R: Read + Seek> PageReader<R> {
    /// ファイルの先頭から読む。
    pub fn new(source: R) -> io::Result<Self> {
        let mut reader = Self {
            source,
            buffer: Vec::new(),
            start: 0,
            offset: 0,
        };
        reader.seek(0)?;
        Ok(reader)
    }

    /// 次に読む位置を変える。
    pub fn seek(&mut self, offset: u64) -> io::Result<()> {
        self.buffer.clear();
        self.start = 0;
        self.offset = offset;
        self.source.seek(SeekFrom::Start(offset))?;
        Ok(())
    }

    /// 次のページを読む。ファイルの終わりまでになければ`None`を返す。
    pub fn next_page(&mut self) -> io::Result<Option<OggPage>> {
        self.next_page_before(u64::MAX)
    }

    /// `limit`より前から始まる、次のページを読む。
    pub fn next_page_before(&mut self, limit: u64) -> io::Result<Option<OggPage>> {
        loop {
            let available = self.fill(HEADER_SIZE)?;
            if available.len() < HEADER_SIZE {
                return Ok(None);
            }
            let found = available
                .windows(CAPTURE_PATTERN.len())
                .position(|bytes| bytes == CAPTURE_PATTERN);
            // 見つからなくても、最後の3バイトは識別用の文字列の途中かもしれない。
            let skip = found.unwrap_or(available.len() - (CAPTURE_PATTERN.len() - 1));
            self.consume(skip);
            if self.offset >= limit {
                return Ok(None);
            }
            if found.is_some() {
                if let Some(page) = self.page_here()? {
                    return Ok(Some(page));
                }
                self.consume(1);
            }
        }
    }

    /// 今の位置から始まるページを読む。正しいページでなければ、位置を変えずに`None`を返す。
    fn page_here(&mut self) -> io::Result<Option<OggPage>> {
        let offset = self.offset;
        let Some(&header) = self.fill(HEADER_SIZE)?.first_chunk::<HEADER_SIZE>() else {
            return Ok(None);
        };
        let [_, _, _, _, version, flags, rest @ ..] = header;
        if version != 0 {
            return Ok(None);
        }
        let body_start = HEADER_SIZE + usize::from(header[HEADER_SIZE - 1]);
        let Some(segments) = self.fill(body_start)?.get(HEADER_SIZE..body_start) else {
            return Ok(None);
        };
        let segments = segments.to_vec();
        let size = body_start
            + segments
                .iter()
                .map(|&size| usize::from(size))
                .sum::<usize>();
        let Some(page) = self.fill(size)?.get(..size) else {
            return Ok(None);
        };
        let crc = [&page[..CRC_OFFSET], &[0; 4], &page[CRC_OFFSET + 4..]]
            .into_iter()
            .fold(0, crc32);
        let word =
            |at: usize| u32::from_le_bytes([rest[at], rest[at + 1], rest[at + 2], rest[at + 3]]);
        if crc != word(16) {
            return Ok(None);
        }
        let granule_position = (u64::from(word(4)) << 32 | u64::from(word(0))) as i64;
        let page = OggPage {
            offset,
            is_continued: flags & 1 != 0,
            is_first: flags & 2 != 0,
            is_last: flags & 4 != 0,
            granule_position: (granule_position != -1).then_some(granule_position),
            serial: word(8),
            sequence: word(12),
            segments,
            body: page[body_start..].to_vec(),
        };
        self.consume(size);
        Ok(Some(page))
    }

    fn consume(&mut self, size: usize) {
        self.start += size;
        self.offset += size as u64;
    }

    /// `size`バイト以上をためて、使っていない部分を返す。ファイルの終わりに達したときは短くなる。
    fn fill(&mut self, size: usize) -> io::Result<&[u8]> {
        if self.buffer.len() - self.start < size {
            self.buffer.drain(..self.start);
            self.start = 0;
            let mut len = self.buffer.len();
            self.buffer.resize(READ_SIZE.max(size), 0);
            let result = loop {
                match self.source.read(&mut self.buffer[len..]) {
                    Ok(0) => break Ok(()),
                    Ok(read) => {
                        len += read;
                        if len >= size {
                            break Ok(());
                        }
                    }
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(error) => break Err(error),
                }
            };
            self.buffer.truncate(len);
            result?;
        }
        Ok(&self.buffer[self.start..])
    }
}

/// `crc`に続けて計算する。上位のビットから処理し、初期値と最後の反転はない。
fn crc32(crc: u32, bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut index = 0;
        while index < 256 {
            let mut value = (index as u32) << 24;
            let mut bit = 0;
            while bit < 8 {
                let carry = value >> 31;
                value = (value << 1) ^ (carry * 0x04C1_1DB7);
                bit += 1;
            }
            table[index] = value;
            index += 1;
        }
        table
    };
    bytes.iter().fold(crc, |crc, &byte| {
        (crc << 8) ^ TABLE[usize::from((crc >> 24) as u8 ^ byte)]
    })
}
