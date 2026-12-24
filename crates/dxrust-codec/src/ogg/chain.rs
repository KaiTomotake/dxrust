use std::io::{self, Read, Seek};

use super::{OggPage, PageReader};

/// 最初のページを探す範囲。公式の`libvorbisfile`と同じ。
const FIRST_PAGE_LIMIT: u64 = 64 * 1024;

/// ファイルから、目的の形式のストリームのページだけを順に選ぶ。
///
/// 同時に流れるストリームに目的の形式が複数あれば、最初のものを選ぶ。つながれたファイルでは、つながれた部分ごとに
/// 1つずつ選ぶ。
pub(crate) struct ChainScanner {
    /// ストリームの最初のページの中身が、目的の形式のものかを調べる。
    is_wanted: fn(&[u8]) -> bool,
    /// 今の部分で選んだストリームの番号。
    serial: Option<u32>,
    /// 今のページの前に、ページがあったか。
    has_page: bool,
    /// ストリームの始まりのページが続いているか。
    is_starting: bool,
}

/// 選んだページ。
pub(crate) struct ChainPage {
    pub page: OggPage,
    /// つながれた部分の、最初のページか。
    pub starts_link: bool,
}

impl ChainScanner {
    pub fn new(is_wanted: fn(&[u8]) -> bool) -> Self {
        Self {
            is_wanted,
            serial: None,
            has_page: false,
            is_starting: false,
        }
    }

    /// 目的のストリームの、次のページを返す。
    pub fn next_page<R: Read + Seek>(
        &mut self,
        pages: &mut PageReader<R>,
    ) -> io::Result<Option<ChainPage>> {
        loop {
            let limit = if self.has_page {
                u64::MAX
            } else {
                FIRST_PAGE_LIMIT
            };
            self.has_page = true;
            let Some(page) = pages.next_page_before(limit)? else {
                return Ok(None);
            };
            let mut starts_link = false;
            if page.is_first {
                // 同時に流れるストリームの始まりは、すべて先頭に並ぶ。その後の始まりは、次につないだもの。
                if !self.is_starting {
                    self.serial = None;
                    self.is_starting = true;
                }
                if self.serial.is_none() && (self.is_wanted)(&page.body) {
                    self.serial = Some(page.serial);
                    starts_link = true;
                }
            } else {
                self.is_starting = false;
            }
            if self.serial == Some(page.serial) {
                return Ok(Some(ChainPage { page, starts_link }));
            }
        }
    }
}
