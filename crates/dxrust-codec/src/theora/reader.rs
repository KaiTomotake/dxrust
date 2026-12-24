//! ファイルの構成の調査、位置の移動、順次の読み取り。

use std::{
    collections::VecDeque,
    io::{Read, Seek},
};

use super::{
    TheoraError,
    TheoraInfo,
    decoder::{Decoder, is_key_frame},
    frame::TheoraFrame,
    header::{self, Identification},
    invalid,
    read_error,
    setup::Setup,
    sound::{TheoraTiming, TimingLink},
};
use crate::ogg::{ChainScanner, OggPage, PacketAssembler, PageReader};

/// Ogg Theoraのファイルから、映像のフレームを順に、または任意の位置から読みます。
///
/// 開くときに全体を1度調べて、長さと、位置の移動に使う目次を作ります。画像の復号は、読むときに行います。
///
/// フレームの番号は、一定の間隔の時刻を表し、最初のフレームが0です。データが欠けた時刻や、壊れて復号できない
/// フレームでは、前のフレームと同じ画像になります。最初のキーフレームより前では、灰色の画像を基に復号します。
///
/// 複数のストリームをつないだファイルは、1つの続いた動画として扱います。音声などが含まれていれば、Theoraの映像だけを
/// 読みます。
///
/// ```no_run
/// use std::{fs::File, io::BufReader};
///
/// use dxrust_codec::theora::TheoraReader;
///
/// let mut reader = TheoraReader::new(BufReader::new(File::open("movie.ogv")?))?;
/// println!("{}コマ/秒", reader.info().frame_rate());
/// while let Some(frame) = reader.read()? {
///     for row in frame.y().rows() {
///         // 上から順に、1行ずつ処理する。
///         println!("{}", row[0]);
///     }
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct TheoraReader<R> {
    pages: PageReader<R>,
    links: Vec<Link>,
    total_frames: u64,
    /// 次に読むフレームの番号。
    position: u64,
    /// 続けて読むための状態。
    cursor: Option<Cursor>,
}

/// つながれたストリームの1つ。
struct Link {
    header: Identification,
    setup_packet: Vec<u8>,
    serial: u32,
    /// つながれた部分の番号。
    section: u64,
    /// 最初のフレームの、書かれた時刻の番号。
    first_time: u64,
    /// 映像のパケット。空なら`start`と`end`が等しく、読む対象に選ばれない。
    packets: Vec<PacketEntry>,
    /// つないだ動画の中での、始まりと終わりの位置。
    start: u64,
    end: u64,
}

struct PacketEntry {
    /// パケットが始まるページの、ファイルの中の位置。
    page_offset: u64,
    /// ストリームの最初のフレームを0とした番号。
    frame: u64,
    /// このパケットを復号するために、最初に復号する必要のあるパケットの番号。
    key: usize,
}

struct Cursor {
    link: usize,
    decoder: Decoder,
    assembler: PacketAssembler,
    packets: VecDeque<Vec<u8>>,
    /// 次に復号する、映像のパケットの番号。
    next: usize,
    /// 今の画像が最初に現れた、つないだ動画の中でのフレームの番号。
    first_frame: u64,
}

const CHANGED_WHILE_READING: TheoraError = invalid("読んでいる間に内容が変わりました");
const INCOMPLETE_HEADERS: TheoraError = invalid("3つのヘッダーがそろっていません");
const TOO_LONG: TheoraError = invalid("フレームの数が多すぎます");

impl<R: Read + Seek> TheoraReader<R> {
    /// ファイルを調べて、先頭から読めるようにします。
    ///
    /// # Errors
    ///
    /// - Theoraの映像がないときは[`TheoraError::UnknownFileFormat`]。
    /// - ヘッダーが壊れているときは[`TheoraError::InvalidData`]。
    /// - Theoraの版が3.2でないとき、幅か高さが16384を超えるとき、途中で大きさなどが変わるときは
    ///   [`TheoraError::Unsupported`]。
    /// - ファイルを読めないときは[`TheoraError::Read`]。
    /// - メモリが足りないときは[`TheoraError::OutOfMemory`]。
    pub fn new(source: R) -> Result<Self, TheoraError> {
        let mut pages = PageReader::new(source).map_err(read_error)?;
        let mut links = scan(&mut pages)?;
        let info = links[0].header.info;
        if links.iter().any(|link| link.header.info != info) {
            return Err(TheoraError::Unsupported {
                reason: "途中で、画像の大きさや形式、1秒当たりのフレームの数の分子か分母が変わります",
            });
        }
        let mut total_frames = 0_u64;
        for link in &mut links {
            link.start = total_frames;
            let len = link.packets.last().map_or(0, |packet| packet.frame + 1);
            total_frames = total_frames.checked_add(len).ok_or(TOO_LONG)?;
            link.end = total_frames;
        }
        Ok(Self {
            pages,
            links,
            total_frames,
            position: 0,
            cursor: None,
        })
    }

    /// 動画の情報を返します。
    pub fn info(&self) -> TheoraInfo {
        self.links[0].header.info
    }

    /// フレームの数を返します。
    ///
    /// データに書かれた時刻から求めるため、データの欠けた時刻も含みます。壊れたファイルでは、ファイルの大きさに
    /// 見合わない、非常に大きな数になることがあります。
    pub fn total_frames(&self) -> u64 {
        self.total_frames
    }

    /// 同じファイルの音声を合わせるための、映像の時刻を返します。[`TheoraSound::new`]に渡します。
    ///
    /// [`TheoraSound::new`]: super::TheoraSound::new
    pub fn timing(&self) -> TheoraTiming {
        let info = self.info();
        TheoraTiming {
            frame_rate: [info.frame_rate_numerator, info.frame_rate_denominator],
            links: (self.links.iter())
                .filter(|link| link.start < link.end)
                .map(|link| TimingLink {
                    section: link.section,
                    start: link.start,
                    first_time: link.first_time,
                })
                .collect(),
        }
    }

    /// 次に読むフレームの番号を返します。
    pub fn position(&self) -> u64 {
        self.position
    }

    /// 次に読むフレームの番号を変えます。
    ///
    /// 次の[`Self::read`]は、必要ならキーフレームまで戻って復号します。少し先への移動では、今の位置から続けます。
    ///
    /// # Errors
    ///
    /// 番号がフレームの数を超えるときは[`TheoraError::FrameOutOfRange`]。
    pub fn seek(&mut self, frame: u64) -> Result<(), TheoraError> {
        if frame > self.total_frames {
            return Err(TheoraError::FrameOutOfRange {
                frame,
                total: self.total_frames,
            });
        }
        self.position = frame;
        Ok(())
    }

    /// 次のフレームを復号して返します。動画の終わりでは`None`を返します。
    ///
    /// # Errors
    ///
    /// ファイルを読めないときは[`TheoraError::Read`]、開いた後に内容が変わり、続きを復号できないときは
    /// [`TheoraError::InvalidData`]、メモリが足りないときは[`TheoraError::OutOfMemory`]。
    /// 位置は変わらず、続けて呼ぶと、同じフレームを読み直します。
    pub fn read(&mut self) -> Result<Option<TheoraFrame<'_>>, TheoraError> {
        if self.position >= self.total_frames {
            return Ok(None);
        }
        let number = self.links.partition_point(|link| link.end <= self.position);
        let link = &self.links[number];
        let frame = self.position - link.start;
        let target = link.packets.partition_point(|packet| packet.frame <= frame) - 1;
        let key = link.packets[target].key;
        // 失敗したら、次は目次から読み直す。
        let mut cursor = match self.cursor.take() {
            Some(cursor) if cursor.link == number && (key..=target + 1).contains(&cursor.next) => {
                cursor
            }
            cursor => self.start(cursor, number, key)?,
        };
        while cursor.next <= target {
            let packet = self.next_packet(&mut cursor)?;
            if cursor.decoder.decode(&packet) {
                let link = &self.links[number];
                cursor.first_frame = link.start + link.packets[cursor.next].frame;
            }
            cursor.next += 1;
        }
        self.position += 1;
        let cursor = self.cursor.insert(cursor);
        Ok(Some(TheoraFrame::new(
            &self.links[number].header,
            &cursor.decoder.layout,
            cursor.decoder.image(),
            cursor.first_frame,
        )))
    }

    /// 映像のパケット`next`から復号する状態を作る。`old`の復号器を使い回せれば使う。
    fn start(
        &mut self,
        old: Option<Cursor>,
        number: usize,
        next: usize,
    ) -> Result<Cursor, TheoraError> {
        let link = &self.links[number];
        let decoder = match old {
            Some(Cursor {
                link, mut decoder, ..
            }) if link == number => {
                decoder.reset();
                decoder
            }
            _ => Decoder::new(&link.header, &link.setup_packet)?,
        };
        let page_offset = link.packets[next].page_offset;
        // 同じページで始まる、前のパケットの数。
        let skipped = next
            - link
                .packets
                .partition_point(|packet| packet.page_offset < page_offset);
        self.pages.seek(page_offset).map_err(read_error)?;
        let mut cursor = Cursor {
            link: number,
            decoder,
            assembler: PacketAssembler::default(),
            packets: VecDeque::new(),
            next,
            first_frame: link.start,
        };
        for _ in 0..skipped {
            self.next_packet(&mut cursor)?;
        }
        Ok(cursor)
    }

    /// 次の映像のパケットを読む。
    fn next_packet(&mut self, cursor: &mut Cursor) -> Result<Vec<u8>, TheoraError> {
        loop {
            if let Some(packet) = cursor.packets.pop_front() {
                return Ok(packet);
            }
            let page = self
                .pages
                .next_page()
                .map_err(read_error)?
                .ok_or(CHANGED_WHILE_READING)?;
            if page.serial == self.links[cursor.link].serial {
                let packets = cursor.assembler.push(&page).into_iter();
                cursor.packets.extend(
                    packets
                        .map(|packet| packet.data)
                        .filter(|packet| header::is_frame(packet)),
                );
            }
        }
    }
}

/// ファイル全体のページを調べる。返す配列は空ではない。
fn scan<R: Read + Seek>(pages: &mut PageReader<R>) -> Result<Vec<Link>, TheoraError> {
    let mut scanner = ChainScanner::new(header::is_identification);
    let mut links = Vec::new();
    let mut current: Option<LinkScan> = None;
    while let Some(next) = scanner.next_page(pages).map_err(read_error)? {
        if next.starts_link
            && let Some(scan) = current.take()
        {
            links.push(scan.finish()?);
        }
        current
            .get_or_insert_with(|| LinkScan::new(next.page.serial, next.section))
            .push(&next.page)?;
    }
    let last = current.ok_or(TheoraError::UnknownFileFormat)?;
    links.push(last.finish()?);
    Ok(links)
}

/// 1つのストリームを調べている途中の状態。
struct LinkScan {
    serial: u32,
    section: u64,
    assembler: PacketAssembler,
    header: Option<Identification>,
    has_comment: bool,
    setup_packet: Option<Vec<u8>>,
    packets: Vec<PacketEntry>,
    /// 最初のフレームの、データに書かれた番号。まだ分からなければ`None`。
    base: Option<u64>,
}

impl LinkScan {
    fn new(serial: u32, section: u64) -> Self {
        Self {
            serial,
            section,
            assembler: PacketAssembler::default(),
            header: None,
            has_comment: false,
            setup_packet: None,
            packets: Vec::new(),
            base: None,
        }
    }

    fn push(&mut self, page: &OggPage) -> Result<(), TheoraError> {
        // ページの最後のパケットから数えるため、先に、このページで終わる映像のパケットを集める。
        let mut found = Vec::new();
        for packet in self.assembler.push(page) {
            if self.header.is_none() {
                self.header = Some(Identification::read(&packet.data)?);
            } else if !self.has_comment {
                header::check_comment(&packet.data)?;
                self.has_comment = true;
            } else if self.setup_packet.is_none() {
                // 壊れていれば、開くときに分かるようにする。
                Setup::read(&packet.data)?;
                self.setup_packet = Some(packet.data);
            } else if header::is_frame(&packet.data) {
                found.push((packet.page_offset, is_key_frame(&packet.data)));
            }
        }
        // 位置は、ページの最後のパケットのもの。
        let last = self
            .header
            .zip(page.granule_position)
            .and_then(|(header, granule)| frame_number(granule, header.granule_shift));
        let count = found.len() as u64;
        for (index, (page_offset, is_key)) in found.into_iter().enumerate() {
            let written = last.and_then(|last| last.checked_sub(count - 1 - index as u64));
            // 番号が戻るデータでも、1つずつは進める。
            let next = self.packets.last().map_or(0, |previous| previous.frame + 1);
            let frame = written.map_or(next, |written| {
                let base = *self.base.get_or_insert(written.saturating_sub(next));
                written.saturating_sub(base).max(next)
            });
            let number = self.packets.len();
            let key = match self.packets.last() {
                Some(previous) if !is_key => previous.key,
                Some(_) => number,
                None => 0,
            };
            self.packets
                .try_reserve(1)
                .map_err(|_| TheoraError::OutOfMemory)?;
            self.packets.push(PacketEntry {
                page_offset,
                frame,
                key,
            });
        }
        Ok(())
    }

    fn finish(self) -> Result<Link, TheoraError> {
        let (Some(header), Some(setup_packet)) = (self.header, self.setup_packet) else {
            return Err(INCOMPLETE_HEADERS);
        };
        Ok(Link {
            header,
            setup_packet,
            serial: self.serial,
            section: self.section,
            first_time: (self.base)
                .map_or(0, |base| base.saturating_sub(header.counts_from_one.into())),
            packets: self.packets,
            // 全体を調べた後に決める。
            start: 0,
            end: 0,
        })
    }
}

/// ページに書かれた位置から、フレームの番号を求める(仕様のA.2.3節)。
///
/// 最初のフレームは、3.2.0版では0、後の版では1になる。
fn frame_number(granule: i64, shift: u32) -> Option<u64> {
    let granule = u64::try_from(granule).ok()?;
    let key_frame = granule >> shift;
    Some(key_frame + (granule - (key_frame << shift)))
}
