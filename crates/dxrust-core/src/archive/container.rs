use std::{
    ffi::OsStr,
    io::{self, Cursor, Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};

use super::{
    ArchiveError,
    huffman,
    key::{Key, KeyString},
    lz,
    new_vec,
    pattern,
};
use crate::{CharCodeFormat, FileInfo, Stream, StreamFunction, file::system_time_from_file_time};

const SIGNATURE: [u8; 2] = *b"DX";
const VERSION: u16 = 8;
const HEAD_SIZE: usize = 64;
/// 鍵を使わないことを表すフラグ。
const FLAG_NO_KEY: u32 = 1;
/// 情報テーブルが圧縮されていないことを表すフラグ。
const FLAG_NO_HEAD_PRESS: u32 = 2;
/// 親のフォルダーや、圧縮後の大きさがないことを表す値。
const NONE: u64 = u64::MAX;
/// Windowsのファイルの属性のうち、フォルダーを表すもの。
const FILE_ATTRIBUTE_DIRECTORY: u64 = 0x10;

const fn corrupted(reason: &'static str) -> ArchiveError {
    ArchiveError::Corrupted { reason }
}

/// 利用者から受け取った、メモリにある書庫。
#[derive(Clone)]
pub(super) struct Image(Arc<dyn AsRef<[u8]> + Send + Sync>);

impl Image {
    pub(super) fn new(image: impl AsRef<[u8]> + Send + Sync + 'static) -> Self {
        Self(Arc::new(image))
    }
}

impl AsRef<[u8]> for Image {
    fn as_ref(&self) -> &[u8] {
        (*self.0).as_ref()
    }
}

/// 書庫のデータの置き場所。
enum Source {
    File {
        function: Arc<dyn StreamFunction>,
        path: PathBuf,
        /// 使っている間に書庫を書き換えられないように、開いたままにする。
        _opened: Mutex<Box<dyn Stream>>,
    },
    Memory(Image),
}

/// 開いた書庫。
pub(super) struct Archive {
    source: Source,
    size: u64,
    /// 鍵を使わない書庫では`None`。
    key_string: Option<KeyString>,
    format: CharCodeFormat,
    data_start: u64,
    /// ハフマン圧縮する、前後の大きさ(バイト)。全体を圧縮する書庫では`None`。
    huffman_edge: Option<u64>,
    /// 情報テーブル。名前、ファイル、フォルダーの順に並ぶ。
    table: Vec<u8>,
    file_table: u64,
    directory_table: u64,
}

/// 書庫の中のフォルダー。
#[derive(Clone, Copy)]
struct Directory {
    parent: u64,
    count: u64,
    entries: u64,
}

/// ファイルかフォルダーの情報。
#[derive(Clone, Copy)]
struct Entry {
    name: u64,
    attributes: u64,
    creation_time: u64,
    last_write_time: u64,
    address: u64,
    size: u64,
    lz_size: Option<u64>,
    huffman_size: Option<u64>,
}

impl Entry {
    const SIZE: usize = 72;

    fn new(bytes: &[u8; Self::SIZE]) -> Self {
        let [
            name,
            attributes,
            creation_time,
            _last_access_time,
            last_write_time,
            address,
            size,
            lz_size,
            huffman_size,
        ] = words(bytes);
        Self {
            name,
            attributes,
            creation_time,
            last_write_time,
            address,
            size,
            lz_size: (lz_size != NONE).then_some(lz_size),
            huffman_size: (huffman_size != NONE).then_some(huffman_size),
        }
    }

    fn is_dir(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY != 0
    }
}

impl Archive {
    pub(super) fn open_file(
        function: Arc<dyn StreamFunction>,
        path: PathBuf,
        key_string: &KeyString,
    ) -> io::Result<Self> {
        let mut stream = function.open(&path)?;
        let mut archive = Self::parse(&mut stream, key_string)?;
        archive.source = Source::File {
            function,
            path,
            _opened: Mutex::new(stream),
        };
        Ok(archive)
    }

    pub(super) fn open_memory(image: Image, key_string: &KeyString) -> io::Result<Self> {
        let mut archive = Self::parse(&mut Cursor::new(&image), key_string)?;
        archive.source = Source::Memory(image);
        Ok(archive)
    }

    pub(super) fn is_in_memory(&self) -> bool {
        matches!(self.source, Source::Memory(_))
    }

    /// `source`を仮の値にして、ヘッダーと情報テーブルを読む。
    fn parse(stream: &mut (impl Read + Seek), key_string: &KeyString) -> io::Result<Self> {
        let size = stream.seek(SeekFrom::End(0))?;
        let head = read_range(stream, 0, size.min(HEAD_SIZE as u64))?;
        if !head.starts_with(&SIGNATURE) || head.len() < 4 {
            return Err(ArchiveError::InvalidSignature.into());
        }
        let version = u16::from_le_bytes([head[2], head[3]]);
        if version != VERSION {
            return Err(ArchiveError::UnsupportedVersion { version }.into());
        }
        let head: &[u8; HEAD_SIZE] = head
            .first_chunk()
            .ok_or(corrupted("ヘッダーが途中で終わっています"))?;
        let (words, _) = head.as_chunks::<8>();
        let word = |index: usize| u64::from_le_bytes(words[index]);
        let half = |index: usize| (word(index / 2) >> (index % 2 * 32)) as u32;

        let table_size = u64::from(half(1));
        let table_start = word(2);
        let code_page = half(10);
        let flags = half(11);
        let huffman_kilobytes = head[48];

        let key_string = (flags & FLAG_NO_KEY == 0).then(|| key_string.clone());
        let is_table_pressed = flags & FLAG_NO_HEAD_PRESS == 0;
        let stored_size = if is_table_pressed {
            size.saturating_sub(table_start)
        } else {
            table_size
        };
        check_range(table_start, stored_size, size)?;
        let mut table = read_range(stream, table_start, stored_size)?;
        if let Some(key_string) = &key_string {
            key_string.archive_key().apply(&mut table, 0);
        }
        if is_table_pressed {
            table = lz::decode(&huffman::decode(&table)?, table_size)?;
        }

        let archive = Self {
            source: Source::Memory(Image::new([])),
            size,
            key_string,
            format: char_code_format(code_page),
            data_start: word(1),
            huffman_edge: (huffman_kilobytes != 0xff).then(|| u64::from(huffman_kilobytes) * 1024),
            table,
            file_table: word(3),
            directory_table: word(4),
        };
        // 鍵文字列の誤りを、ここで検出する。
        let root = archive.directory(0)?;
        if root.parent != NONE {
            return Err(corrupted("最上位のフォルダーの情報が不正です").into());
        }
        archive.entries(&root)?;
        Ok(archive)
    }

    /// 情報テーブルのうち、`base`から`address`だけ後の`size`バイト。
    fn table_range(&self, base: u64, address: u64, size: u64) -> Result<&[u8], ArchiveError> {
        let range = || {
            let start = base.checked_add(address)?;
            let end = start.checked_add(size)?;
            self.table
                .get(usize::try_from(start).ok()?..usize::try_from(end).ok()?)
        };
        range().ok_or(corrupted("情報テーブルの範囲を超える位置を指しています"))
    }

    fn directory(&self, address: u64) -> Result<Directory, ArchiveError> {
        let bytes = self.table_range(self.directory_table, address, 32)?;
        let [_, parent, count, entries] = words(bytes);
        Ok(Directory {
            parent,
            count,
            entries,
        })
    }

    /// `directory`にあるファイルとフォルダーの情報。[`Entry::new`]で変換する。
    fn entries(&self, directory: &Directory) -> Result<&[[u8; Entry::SIZE]], ArchiveError> {
        let size = directory.count.saturating_mul(Entry::SIZE as u64);
        let bytes = self.table_range(self.file_table, directory.entries, size)?;
        Ok(bytes.as_chunks().0)
    }

    /// 英字を大文字にした名前。
    fn upper_name(&self, entry: &Entry) -> Result<&[u8], ArchiveError> {
        self.until_nul(self.upper_name_area(entry)?)
    }

    /// 英字を大文字にした名前と、その後の余白。
    fn upper_name_area(&self, entry: &Entry) -> Result<&[u8], ArchiveError> {
        self.table_range(entry.name, 4, self.name_length(entry)?)
    }

    /// 元の名前。大文字の名前の後に、同じ大きさで記録されている。
    fn original_name(&self, entry: &Entry) -> Result<&[u8], ArchiveError> {
        let length = self.name_length(entry)?;
        self.until_nul(self.table_range(entry.name, 4 + length, length)?)
    }

    /// 1つの名前に使う大きさ(バイト)。
    fn name_length(&self, entry: &Entry) -> Result<u64, ArchiveError> {
        // 4で割った長さの後に、照合を速めるための検査値がある。検査値は使わない。
        let head = self.table_range(0, entry.name, 4)?;
        Ok(u64::from(u16::from_le_bytes([head[0], head[1]])) * 4)
    }

    fn until_nul<'a>(&self, bytes: &'a [u8]) -> Result<&'a [u8], ArchiveError> {
        let unit = unit_size(self.format);
        let length = bytes
            .chunks_exact(unit)
            .position(|unit| unit.iter().all(|&byte| byte == 0))
            .ok_or(corrupted("名前の終わりがありません"))?;
        Ok(&bytes[..length * unit])
    }

    /// `directory`から、名前の合うファイルかフォルダーを探す。
    fn find_entry(
        &self,
        directory: &Directory,
        name: &str,
        is_dir: bool,
    ) -> Result<Option<Entry>, ArchiveError> {
        let name = match self.format.encode(&name.to_ascii_uppercase()) {
            Ok(encoded) if !name.contains('\0') => encoded,
            _ => return Ok(None),
        };
        let nul = &[0; 4][..unit_size(self.format)];
        for entry in self.entries(directory)?.iter().map(Entry::new) {
            // 長い名前が多くても遅くならないように、終わりを探さずに比べる。
            let rest = self.upper_name_area(&entry)?.strip_prefix(&*name);
            if entry.is_dir() == is_dir && rest.is_some_and(|rest| rest.starts_with(nul)) {
                return Ok(Some(entry));
            }
        }
        Ok(None)
    }

    /// 最上位から順に`names`のフォルダーをたどる。途中のフォルダーの情報も、上から順に返す。
    fn walk(&self, names: &[&str]) -> Result<Option<(Directory, Vec<Entry>)>, ArchiveError> {
        let mut directory = self.directory(0)?;
        let mut parents = vec![];
        for name in names {
            let Some(entry) = self.find_entry(&directory, name, true)? else {
                return Ok(None);
            };
            directory = self.directory(entry.address)?;
            parents.push(entry);
        }
        Ok(Some((directory, parents)))
    }

    /// 書庫の最上位からのパスで、ファイルを探す。
    fn find_file(&self, path: &Path) -> Result<Option<(Entry, Vec<Entry>)>, ArchiveError> {
        let names = names(path);
        let Some((name, folders)) = names.as_deref().and_then(<[_]>::split_last) else {
            return Ok(None);
        };
        let Some((directory, parents)) = self.walk(folders)? else {
            return Ok(None);
        };
        let entry = self.find_entry(&directory, name, false)?;
        Ok(entry.map(|entry| (entry, parents)))
    }

    /// 書庫の最上位からのパスで指定したファイルがあるかを返す。フォルダーは含まない。
    pub(super) fn contains(&self, path: &Path) -> Result<bool, ArchiveError> {
        Ok(self.find_file(path)?.is_some())
    }

    /// 書庫の中のファイルを開く。なければ`None`を返す。
    ///
    /// 圧縮されたファイルは、ここですべて展開する。
    pub(super) fn open(&self, path: &Path) -> io::Result<Option<Box<dyn Stream>>> {
        let Some((entry, parents)) = self.find_file(path)? else {
            return Ok(None);
        };
        let start = self
            .data_start
            .checked_add(entry.address)
            .ok_or(corrupted("ファイルの位置が不正です"))?;
        let key = self
            .key_string
            .as_ref()
            .map(|key_string| self.file_key(key_string, &entry, &parents))
            .transpose()?;

        if entry.lz_size.is_none() && entry.huffman_size.is_none() {
            check_range(start, entry.size, self.size)?;
            let mut source = self.open_source()?;
            source.seek(SeekFrom::Start(start))?;
            return Ok(Some(Box::new(StoredFile {
                source,
                start,
                size: entry.size,
                position: 0,
                key,
            })));
        }
        let data = self.unpack(&entry, start, key)?;
        Ok(Some(Box::new(Cursor::new(data))))
    }

    fn file_key(
        &self,
        key_string: &KeyString,
        entry: &Entry,
        parents: &[Entry],
    ) -> Result<Key, ArchiveError> {
        let names = std::iter::once(entry)
            .chain(parents.iter().rev())
            .map(|entry| self.upper_name(entry))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(key_string.file_key(names, unit_size(self.format)))
    }

    /// 圧縮されたファイルを展開する。
    fn unpack(&self, entry: &Entry, start: u64, key: Option<Key>) -> io::Result<Vec<u8>> {
        // ハフマン圧縮を展開した後の大きさ。
        let inner_size = entry.lz_size.unwrap_or(entry.size);
        // 前後だけがハフマン圧縮されていれば、その間の、圧縮されていない部分の大きさ。
        let middle = match (entry.huffman_size, self.huffman_edge) {
            (Some(_), Some(edge)) if inner_size > edge * 2 => Some((edge, inner_size - edge * 2)),
            _ => None,
        };
        let stored_size = entry
            .huffman_size
            .unwrap_or(inner_size)
            .checked_add(middle.map_or(0, |(_, size)| size))
            .ok_or(corrupted("ファイルの大きさが不正です"))?;
        check_range(start, stored_size, self.size)?;
        let mut data = read_range(&mut self.open_source()?, start, stored_size)?;
        if let Some(key) = key {
            key.apply(&mut data, entry.size);
        }

        if let Some(huffman_size) = entry.huffman_size {
            // `stored_size`のメモリを確保できたため、`usize`に収まる。
            let (pressed, rest) = data.split_at(huffman_size as usize);
            let decoded = huffman::decode(pressed)?;
            let expected_size = middle.map_or(inner_size, |(edge, _)| edge * 2);
            if decoded.len() as u64 != expected_size {
                return Err(corrupted("ハフマン圧縮の展開後の大きさが一致しません").into());
            }
            data = match middle {
                Some(_) => {
                    let (front, back) = decoded.split_at(decoded.len() / 2);
                    let mut joined = new_vec(inner_size)?;
                    joined.extend_from_slice(front);
                    joined.extend_from_slice(rest);
                    joined.extend_from_slice(back);
                    joined
                }
                None => decoded,
            };
        }
        if entry.lz_size.is_some() {
            data = lz::decode(&data, entry.size)?;
        }
        Ok(data)
    }

    fn open_source(&self) -> io::Result<Box<dyn Stream>> {
        match &self.source {
            Source::File { function, path, .. } => function.open(path),
            Source::Memory(image) => Ok(Box::new(Cursor::new(image.clone()))),
        }
    }

    /// 条件に合うファイルとフォルダーを検索する。検索するフォルダーがなければ`None`を返す。
    pub(super) fn find(
        self: &Arc<Self>,
        path: &Path,
    ) -> io::Result<Option<impl Iterator<Item = io::Result<FileInfo>> + use<>>> {
        let names = names(path);
        let Some((pattern, folders)) = names.as_deref().and_then(<[_]>::split_last) else {
            return Ok(None);
        };
        let Some((directory, _)) = self.walk(folders)? else {
            return Ok(None);
        };
        let entries = self.entries(&directory)?;
        self.check_names(entries)?;
        let count = entries.len();
        let archive = Arc::clone(self);
        let pattern = (*pattern).to_owned();
        Ok(Some((0..count).filter_map(move |index| {
            let entry = match archive.entries(&directory) {
                Ok(entries) => Entry::new(entries.get(index)?),
                Err(error) => return Some(Err(error.into())),
            };
            match archive.file_info(&entry) {
                Ok((name, _)) if !pattern::matches(&pattern, &name) => None,
                Ok((_, info)) => Some(Ok(info)),
                Err(error) => Some(Err(error)),
            }
        })))
    }

    /// 1つのフォルダーの名前が、情報テーブルに収まる大きさであることを確かめる。
    ///
    /// 同じフォルダーの名前は互いに異なるため、正しい書庫では重ならない。
    /// 多くのファイルが1つの長い名前を指す書庫で、検索結果が大きくなりすぎるのを防ぐ。
    fn check_names(&self, entries: &[[u8; Entry::SIZE]]) -> Result<(), ArchiveError> {
        let mut rest = self.table.len() as u64;
        for entry in entries.iter().map(Entry::new) {
            let size = 4 + self.name_length(&entry)? * 2;
            rest = rest
                .checked_sub(size)
                .ok_or(corrupted("複数のファイルの名前が重なっています"))?;
        }
        Ok(())
    }

    fn file_info(&self, entry: &Entry) -> io::Result<(String, FileInfo)> {
        let name = self
            .format
            .decode(self.original_name(entry)?)
            .map_err(|_| corrupted("名前を文字として読めません"))?;
        // フォルダーのパスとつないだときに、その外を指さないようにする。
        if matches!(name.as_str(), "" | "." | "..") || name.contains(['/', '\\', ':']) {
            return Err(corrupted("ファイル名に使えない名前があります").into());
        }
        let info = FileInfo {
            name: (&name).into(),
            is_dir: entry.is_dir(),
            size: entry.size,
            creation_time: system_time_from_file_time(entry.creation_time),
            last_write_time: system_time_from_file_time(entry.last_write_time),
        };
        Ok((name, info))
    }
}

/// パスを名前に分ける。`.`と`..`を取り除き、最上位より上には移動しない。書庫にありえない名前があれば`None`を返す。
fn names(path: &Path) -> Option<Vec<&str>> {
    let mut names = vec![];
    for component in path.components() {
        match component {
            Component::Normal(name) => names.push(OsStr::to_str(name)?),
            Component::ParentDir => {
                names.pop();
            }
            Component::RootDir | Component::CurDir => {}
            Component::Prefix(_) => return None,
        }
    }
    Some(names)
}

/// 8バイトずつ読む。`bytes`の長さは`N * 8`であること。
fn words<const N: usize>(bytes: &[u8]) -> [u64; N] {
    let (words, _) = bytes.as_chunks::<8>();
    std::array::from_fn(|index| u64::from_le_bytes(words[index]))
}

fn char_code_format(code_page: u32) -> CharCodeFormat {
    match code_page {
        936 => CharCodeFormat::Gb2312,
        949 => CharCodeFormat::Uhc,
        950 => CharCodeFormat::Big5,
        1200 => CharCodeFormat::Utf16Le,
        1201 => CharCodeFormat::Utf16Be,
        1252 => CharCodeFormat::Windows1252,
        32764 => CharCodeFormat::Iso8859_15,
        32766 => CharCodeFormat::Utf32Le,
        32767 => CharCodeFormat::Utf32Be,
        65001 => CharCodeFormat::Utf8,
        // 原典と同じく、932と、記録がない場合を含む。
        _ => CharCodeFormat::ShiftJis,
    }
}

/// 終端のヌル文字などの、文字コードの単位の大きさ(バイト)。
fn unit_size(format: CharCodeFormat) -> usize {
    match format {
        CharCodeFormat::Utf16Le | CharCodeFormat::Utf16Be => 2,
        CharCodeFormat::Utf32Le | CharCodeFormat::Utf32Be => 4,
        _ => 1,
    }
}

/// データの範囲が、大きさ`size`の書庫に収まることを確かめる。
fn check_range(start: u64, length: u64, size: u64) -> Result<(), ArchiveError> {
    match start.checked_add(length) {
        Some(end) if end <= size => Ok(()),
        _ => Err(corrupted("データが書庫の終わりを超えています")),
    }
}

/// `start`から`size`バイトを読む。
pub(super) fn read_range(
    stream: &mut (impl Read + Seek),
    start: u64,
    size: u64,
) -> io::Result<Vec<u8>> {
    let mut data = new_vec(size)?;
    // メモリを確保できたため、`usize`に収まる。
    data.resize(size as usize, 0);
    stream.seek(SeekFrom::Start(start))?;
    stream.read_exact(&mut data)?;
    Ok(data)
}

/// 書庫にそのまま入っているファイル。
struct StoredFile {
    /// 位置は、常に`start + position`にある。
    source: Box<dyn Stream>,
    start: u64,
    size: u64,
    position: u64,
    key: Option<Key>,
}

impl Read for StoredFile {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let remaining = self.size.saturating_sub(self.position);
        let length = usize::try_from(remaining).map_or(buffer.len(), |size| size.min(buffer.len()));
        if length == 0 {
            return Ok(0);
        }
        let length = self.source.read(&mut buffer[..length])?;
        if let Some(key) = self.key {
            // 鍵の始まりは、ファイルの大きさによって変わる。
            key.apply(&mut buffer[..length], self.size + self.position);
        }
        self.position += length as u64;
        Ok(length)
    }
}

impl Seek for StoredFile {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        let position = match position {
            SeekFrom::Start(position) => Some(position),
            SeekFrom::End(offset) => self.size.checked_add_signed(offset),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
        };
        let target =
            position.and_then(|position| Some((position, self.start.checked_add(position)?)));
        let (position, source_position) =
            target.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        self.source.seek(SeekFrom::Start(source_position))?;
        self.position = position;
        Ok(position)
    }
}
