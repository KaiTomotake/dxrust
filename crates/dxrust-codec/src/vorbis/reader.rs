//! ファイルの構成の調査、位置の移動、順次の読み取り。

use std::{
    collections::VecDeque,
    io::{Read, Seek},
};

use dxrust_core::{LoopArea, SampleFormat, SoundDataError, SoundFormat};

use super::{
    OggComment,
    bits::BitReader,
    decoder::Decoder,
    header::{self, Identification, Modes, Setup},
    invalid,
};
use crate::ogg::{OggPage, PacketAssembler, PageReader};

/// 最初のページを探す範囲。公式の`libvorbisfile`と同じ。
const FIRST_PAGE_LIMIT: u64 = 64 * 1024;

/// ファイル全体の設定ヘッダーの表が持てる値の数は、この2つの値と、設定ヘッダーのバイト数で決まる。
///
/// 小さなファイルで、大量のメモリと時間を使わせないためのもの。公式の符号化器が作る表は、1つのストリームで
/// 10万に満たず、1バイト当たり20ほどになる。
const BASE_BUDGET: usize = 1 << 20;
const BUDGET_PER_BYTE: usize = 64;

/// Ogg Vorbisのファイルを、先頭から少しずつ、または任意の位置から読みます。
///
/// 開くときに全体を1度調べて、長さと、位置の移動に使う目次を作ります。標本の復号は、読むときに行います。
///
/// 複数のストリームをつないだファイルは、1つの続いた音として扱います。映像などが含まれていれば、Vorbisの音だけを
/// 読みます。壊れたページは読み飛ばし、その分だけ短い音になります。
///
/// ```no_run
/// use std::{fs::File, io::BufReader};
///
/// use dxrust_codec::vorbis::VorbisReader;
///
/// let mut reader = VorbisReader::new(BufReader::new(File::open("music.ogg")?))?;
/// let mut samples = vec![0.0; 1024 * usize::from(reader.format().channels)];
/// // 1秒の位置から読む。
/// reader.seek(reader.format().samples_per_sec.into())?;
/// let count = reader.read(&mut samples)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct VorbisReader<R> {
    pages: PageReader<R>,
    format: SoundFormat,
    links: Vec<Link>,
    total_samples: u64,
    /// 次に読む標本の位置。
    position: u64,
    /// `position`から続けて読むための状態。
    cursor: Option<Cursor>,
}

/// つながれたストリームの1つ。
struct Link {
    header: Identification,
    setup_packet: Vec<u8>,
    comments: Vec<OggComment>,
    serial: u32,
    index: Vec<IndexEntry>,
    /// 復号した標本のうち、先頭で捨てる数。
    skip: u64,
    /// 捨てた後の長さ。
    len: u64,
    /// つないだ音の中での、終わりの位置。
    end: u64,
}

/// ページで始まる最初の音声パケットから読むための情報。
struct IndexEntry {
    page_offset: u64,
    /// そのパケットより前の標本の数。
    position: u64,
    /// 前のブロックが長いか。最初のブロックなら`None`。
    previous: Option<bool>,
}

struct Cursor {
    link: usize,
    decoder: Decoder,
    assembler: PacketAssembler,
    packets: VecDeque<Vec<u8>>,
    /// 今のブロックの標本の、終わりの位置。
    block_end: u64,
    previous: Option<bool>,
    /// 今のブロックの標本と、そのうち使った数。
    block: Vec<f32>,
    used: usize,
}

impl<R: Read + Seek> VorbisReader<R> {
    /// ファイルを調べて、先頭から読めるようにします。
    ///
    /// # Errors
    ///
    /// - Vorbisの音がないときは[`SoundDataError::UnknownFileFormat`]。
    /// - 内容が壊れているときは[`SoundDataError::InvalidOgg`]。
    /// - チャンネルが8を超えるときは[`SoundDataError::UnsupportedFormat`]。
    /// - Vorbisの版が新しいとき、途中でチャンネルの数やサンプリング周波数が変わるとき、設定ヘッダーの表が
    ///   極端に大きいときは[`SoundDataError::UnsupportedOgg`]。
    /// - ファイルを読めないときは[`SoundDataError::Read`]。
    /// - 復号に使う表のメモリが足りないときは[`SoundDataError::OutOfMemory`]。
    pub fn new(source: R) -> Result<Self, SoundDataError> {
        let mut pages = PageReader::new(source).map_err(read_error)?;
        let mut links = scan(&mut pages)?;
        let format = sound_format(&links[0].header)?;
        if links
            .iter()
            .any(|link| sound_format(&link.header) != Ok(format))
        {
            return Err(SoundDataError::UnsupportedOgg {
                reason: "途中で、チャンネルの数かサンプリング周波数が変わります",
            });
        }
        let mut total_samples = 0;
        for link in &mut links {
            total_samples += link.len;
            link.end = total_samples;
        }
        Ok(Self {
            pages,
            format,
            total_samples,
            links,
            position: 0,
            cursor: None,
        })
    }

    /// [`Self::read`]で読む標本の形式を返します。標本は32ビット浮動小数点数です。
    ///
    /// 3チャンネル以上では、`channel_mask`に、仕様で決められたスピーカーの位置が入ります。
    pub fn format(&self) -> SoundFormat {
        self.format
    }

    /// 音の長さをサンプル数で返します。
    pub fn total_samples(&self) -> u64 {
        self.total_samples
    }

    /// 次に読む位置をサンプル数で返します。
    pub fn position(&self) -> u64 {
        self.position
    }

    /// コメントを、書かれた順に返します。複数のストリームをつないだファイルでは、最初のストリームのものです。
    pub fn comments(&self) -> &[OggComment] {
        &self.links[0].comments
    }

    /// コメントの`LOOPSTART`と`LOOPLENGTH`に書かれたループ範囲を返します。単位はサンプル数です。
    ///
    /// `LOOPSTART`だけなら終わりは音の終わり、`LOOPLENGTH`だけなら始まりは0です。音の長さに合うかは確かめません。
    pub fn loop_area(&self) -> Option<LoopArea> {
        super::loop_area(self.comments())
    }

    /// 次に読む位置を変えます。
    ///
    /// # Errors
    ///
    /// 位置が音の長さを超えるときは[`SoundDataError::PositionOutOfRange`]。
    pub fn seek(&mut self, position: u64) -> Result<(), SoundDataError> {
        if position > self.total_samples {
            return Err(SoundDataError::PositionOutOfRange {
                position,
                total: self.total_samples,
            });
        }
        if position != self.position {
            self.position = position;
            self.cursor = None;
        }
        Ok(())
    }

    /// 標本を読み、読んだサンプル数(1組を1と数えた数)を返します。
    ///
    /// `samples`には、同時に鳴る標本の組を順に書き込みます。1組に満たない余りは使いません。
    /// 組の中のチャンネルの順は、WAVファイルと同じです。音の終わりに達したときだけ、`samples`に入る数より少なくなります。
    /// 値は-1から1までを基準とし、少し超えることもあります。無限大と非数は含みません。
    ///
    /// # Errors
    ///
    /// ファイルを読めないときは[`SoundDataError::Read`]、開いた後に内容が変わり、続きを復号できないときは
    /// [`SoundDataError::InvalidOgg`]、復号に使う表のメモリが足りないときは[`SoundDataError::OutOfMemory`]。
    /// 位置は、最後に書き込んだ標本の次になります。続けて呼ぶと、その位置から読み直します。
    pub fn read(&mut self, samples: &mut [f32]) -> Result<usize, SoundDataError> {
        let channels = usize::from(self.format.channels);
        let rounded = samples.len() - samples.len() % channels;
        let samples = &mut samples[..rounded];
        let mut written = 0;
        while written < samples.len() && self.position < self.total_samples {
            // 失敗したら、次は目次から読み直す。
            let mut cursor = match self.cursor.take() {
                Some(cursor) => cursor,
                None => self.start()?,
            };
            let link_rest = self.links[cursor.link].end - self.position;
            let rest = &cursor.block[cursor.used..];
            let len = rest.len().min(samples.len() - written).min(
                usize::try_from(link_rest)
                    .unwrap_or(usize::MAX)
                    .saturating_mul(channels),
            );
            if len == 0 {
                self.next_block(&mut cursor)?;
            } else {
                samples[written..written + len].copy_from_slice(&rest[..len]);
                cursor.used += len;
                written += len;
                self.position += (len / channels) as u64;
            }
            if self.position < self.links[cursor.link].end {
                self.cursor = Some(cursor);
            }
        }
        Ok(written / channels)
    }

    /// `position`から読み始める状態を作る。`position`は音の長さより小さくなければならない。
    fn start(&mut self) -> Result<Cursor, SoundDataError> {
        let number = self.links.partition_point(|link| link.end <= self.position);
        let link = &self.links[number];
        let target = self.position - (link.end - link.len) + link.skip;
        // 目的の標本を含むブロックには、その前のブロックも必要になる。1つ前の目次から始めれば、必ず含まれる。
        let after = link.index.partition_point(|entry| entry.position <= target);
        let entry = &link.index[after.saturating_sub(2)];
        self.pages.seek(entry.page_offset).map_err(read_error)?;
        let mut cursor = Cursor {
            link: number,
            decoder: Decoder::new(link.header, &link.setup_packet)?,
            assembler: PacketAssembler::default(),
            packets: VecDeque::new(),
            block_end: entry.position,
            previous: entry.previous,
            block: Vec::new(),
            used: 0,
        };
        while cursor.block_end <= target {
            self.next_block(&mut cursor)?;
        }
        let channels = usize::from(self.format.channels);
        let rest = (cursor.block_end - target) as usize * channels;
        cursor.used = cursor
            .block
            .len()
            .checked_sub(rest)
            .ok_or(CHANGED_WHILE_READING)?;
        Ok(cursor)
    }

    /// 次のブロックを復号する。
    fn next_block(&mut self, cursor: &mut Cursor) -> Result<(), SoundDataError> {
        let link = &self.links[cursor.link];
        let packet = loop {
            if let Some(packet) = cursor.packets.pop_front() {
                break packet;
            }
            let page = self
                .pages
                .next_page()
                .map_err(read_error)?
                .ok_or(CHANGED_WHILE_READING)?;
            if page.serial == link.serial {
                let packets = cursor.assembler.push(&page);
                cursor
                    .packets
                    .extend(packets.into_iter().map(|packet| packet.data));
            }
        };
        if let Some(is_long) = cursor.decoder.is_long(&packet) {
            let order = channel_order(link.header.channels);
            cursor.decoder.decode(&packet, order, &mut cursor.block);
            cursor.used = 0;
            cursor.block_end += link.header.block_len(cursor.previous, is_long);
            cursor.previous = Some(is_long);
        }
        Ok(())
    }
}

const CHANGED_WHILE_READING: SoundDataError = invalid("読んでいる間に内容が変わりました");

pub(super) fn read_error(error: std::io::Error) -> SoundDataError {
    SoundDataError::Read {
        source: error.into(),
    }
}

impl Identification {
    /// 前のブロックと重ねて得られる標本の数。
    fn block_len(&self, previous: Option<bool>, is_long: bool) -> u64 {
        let size = |is_long| self.block_sizes[usize::from(is_long)] as u64;
        previous.map_or(0, |previous| (size(previous) + size(is_long)) / 4)
    }
}

/// WAVファイルの順に並べたときの、Vorbisのチャンネルの番号。
fn channel_order(channels: u8) -> &'static [usize] {
    match channels {
        1 => &[0],
        3 => &[0, 2, 1],
        4 => &[0, 1, 2, 3],
        5 => &[0, 2, 1, 3, 4],
        6 => &[0, 2, 1, 5, 3, 4],
        7 => &[0, 2, 1, 6, 5, 3, 4],
        8 => &[0, 2, 1, 7, 5, 6, 3, 4],
        // 9以上は、開くときに拒否している。
        _ => &[0, 1],
    }
}

fn sound_format(header: &Identification) -> Result<SoundFormat, SoundDataError> {
    let channel_mask = match header.channels {
        1 | 2 => 0,
        3 => 0x007,
        4 => 0x033,
        5 => 0x037,
        6 => 0x03F,
        7 => 0x70F,
        8 => 0x63F,
        channels => {
            return Err(SoundDataError::UnsupportedFormat {
                channels: channels.into(),
                samples_per_sec: header.samples_per_sec,
            });
        }
    };
    Ok(SoundFormat {
        channel_mask,
        ..SoundFormat::new(
            header.samples_per_sec,
            header.channels.into(),
            SampleFormat::F32,
        )
    })
}

/// ファイル全体のページを調べる。返す配列は空ではない。
fn scan<R: Read + Seek>(pages: &mut PageReader<R>) -> Result<Vec<Link>, SoundDataError> {
    let mut scanner = Scanner::default();
    let mut budget = BASE_BUDGET;
    while let Some(page) = scanner.next_page(pages)? {
        if let Some(scan) = scanner.select(&page)? {
            scan.push(&page, &mut budget)?;
        }
    }
    scanner.finish_link()?;
    if scanner.links.is_empty() {
        return Err(SoundDataError::UnknownFileFormat);
    }
    Ok(scanner.links)
}

/// 最初のストリームのコメントだけを読む。
pub(super) fn scan_comments<R: Read + Seek>(source: R) -> Result<Vec<OggComment>, SoundDataError> {
    let mut pages = PageReader::new(source).map_err(read_error)?;
    let mut scanner = Scanner::default();
    while let Some(page) = scanner.next_page(&mut pages)? {
        if let Some(scan) = scanner.select(&page)?
            && let Some(comments) = scan.push_until_comments(&page)?
        {
            return Ok(comments);
        }
    }
    Err(if scanner.current.is_some() {
        INCOMPLETE_HEADERS
    } else {
        SoundDataError::UnknownFileFormat
    })
}

const INCOMPLETE_HEADERS: SoundDataError = invalid("3つのヘッダーがそろっていません");

#[derive(Default)]
struct Scanner {
    links: Vec<Link>,
    current: Option<LinkScan>,
    /// 今のページの前に、ページがあったか。
    has_page: bool,
    /// ストリームの始まりのページが続いているか。
    is_starting: bool,
}

impl Scanner {
    fn next_page<R: Read + Seek>(
        &mut self,
        pages: &mut PageReader<R>,
    ) -> Result<Option<OggPage>, SoundDataError> {
        let limit = if self.has_page {
            u64::MAX
        } else {
            FIRST_PAGE_LIMIT
        };
        self.has_page = true;
        pages.next_page_before(limit).map_err(read_error)
    }

    /// `page`が、今調べているVorbisのストリームのものなら、その状態を返す。
    fn select(&mut self, page: &OggPage) -> Result<Option<&mut LinkScan>, SoundDataError> {
        if page.is_first {
            // 同時に流れるストリームの始まりは、すべて先頭に並ぶ。その後の始まりは、次につないだもの。
            if !self.is_starting {
                self.finish_link()?;
                self.is_starting = true;
            }
            if self.current.is_none() && header::is_identification(&page.body) {
                self.current = Some(LinkScan::new(page.serial));
            }
        } else {
            self.is_starting = false;
        }
        Ok(self
            .current
            .as_mut()
            .filter(|scan| scan.serial == page.serial))
    }

    fn finish_link(&mut self) -> Result<(), SoundDataError> {
        if let Some(scan) = self.current.take() {
            self.links.push(scan.finish()?);
        }
        Ok(())
    }
}

/// 1つのストリームを調べている途中の状態。
struct LinkScan {
    serial: u32,
    assembler: PacketAssembler,
    header: Option<Identification>,
    comments: Option<Vec<OggComment>>,
    setup: Option<(Vec<u8>, Modes)>,
    index: Vec<IndexEntry>,
    /// ここまでの標本の数。
    len: u64,
    previous: Option<bool>,
    /// 位置の書かれた最初のページと、最後の2つのページ。
    first: Option<Anchor>,
    before_last: Option<Anchor>,
    last: Option<Anchor>,
}

/// ページに書かれた位置と、そこまでの標本の数。
#[derive(Clone, Copy)]
struct Anchor {
    granule_position: i128,
    len: u64,
    is_last_page: bool,
}

impl LinkScan {
    fn new(serial: u32) -> Self {
        Self {
            serial,
            assembler: PacketAssembler::default(),
            header: None,
            comments: None,
            setup: None,
            index: Vec::new(),
            len: 0,
            previous: None,
            first: None,
            before_last: None,
            last: None,
        }
    }

    /// コメントまでを読む。コメントより後は調べない。
    fn push_until_comments(
        &mut self,
        page: &OggPage,
    ) -> Result<Option<Vec<OggComment>>, SoundDataError> {
        for packet in self.assembler.push(page) {
            if self.header.is_some() {
                return header::read_comments(&packet.data).map(Some);
            }
            self.header = Some(Identification::read(&packet.data)?);
        }
        Ok(None)
    }

    /// `budget`は、設定ヘッダーの表に使える値の数。
    fn push(&mut self, page: &OggPage, budget: &mut usize) -> Result<(), SoundDataError> {
        for packet in self.assembler.push(page) {
            let Some(header) = self.header else {
                self.header = Some(Identification::read(&packet.data)?);
                continue;
            };
            let Some((_, modes)) = &self.setup else {
                if self.comments.is_none() {
                    self.comments = Some(header::read_comments(&packet.data)?);
                } else {
                    *budget =
                        budget.saturating_add(packet.data.len().saturating_mul(BUDGET_PER_BYTE));
                    let modes = Setup::read(&packet.data, &header, budget)?.modes;
                    self.setup = Some((packet.data, modes));
                }
                continue;
            };
            let Some(mode) = modes.read(&mut BitReader::new(&packet.data)) else {
                continue;
            };
            if self
                .index
                .last()
                .is_none_or(|entry| entry.page_offset != packet.page_offset)
            {
                self.index.push(IndexEntry {
                    page_offset: packet.page_offset,
                    position: self.len,
                    previous: self.previous,
                });
            }
            self.len += header.block_len(self.previous, mode.is_long);
            self.previous = Some(mode.is_long);
        }
        // ヘッダーのページの位置は使わない。
        if let Some(granule_position) = page.granule_position
            && self.previous.is_some()
        {
            let anchor = Anchor {
                granule_position: granule_position.into(),
                len: self.len,
                is_last_page: page.is_last,
            };
            self.first.get_or_insert(anchor);
            self.before_last = self.last.replace(anchor);
        }
        Ok(())
    }

    fn finish(self) -> Result<Link, SoundDataError> {
        let (skip, cut) = self.trims();
        let (Some(header), Some(comments), Some((setup_packet, _))) =
            (self.header, self.comments, self.setup)
        else {
            return Err(INCOMPLETE_HEADERS);
        };
        Ok(Link {
            header,
            setup_packet,
            comments,
            serial: self.serial,
            index: self.index,
            skip,
            len: self.len.saturating_sub(skip).saturating_sub(cut),
            // 全体を調べた後に決める。
            end: 0,
        })
    }

    /// 位置の情報から、先頭と末尾で捨てる標本の数を求める。
    fn trims(&self) -> (u64, u64) {
        let (Some(first), Some(last)) = (self.first, self.last) else {
            return (0, 0);
        };
        let clamp = |samples: i128| samples.clamp(0, self.len.into()) as u64;
        // 最初のページの位置が、復号できる数より小さければ、始まりは0より前にある。
        let excess = clamp(i128::from(first.len) - first.granule_position);
        match self.before_last {
            // 1ページだけのときは、最後のページとして扱うように決められている。
            None if last.is_last_page => (0, excess),
            None => (excess, 0),
            Some(before) => {
                let end = before.granule_position + i128::from(last.len - before.len);
                (excess, clamp(end - last.granule_position))
            }
        }
    }
}
