use std::{
    fmt,
    io::{self, Read, Seek, SeekFrom},
};

use super::{FileError, Stream, detect};
use crate::CharCodeFormat;

/// まとめて読む大きさ。文字を1つずつ読むときに、読み込み元を呼ぶ回数を減らす。
const BUFFER_SIZE: usize = 8 * 1024;
/// 文字コードの判定に使う最大の大きさ。原典と同じ。
const SAMPLE_SIZE: u64 = 1024 * 1024;

/// 読み込み用に開いたファイルです。DxLibの`FileRead_open`が返すハンドルに当たり、破棄すると閉じます。
///
/// `Dx`の`file_read_open`で開くか、[`FileRead::open_mem`]、[`FileRead::new`]で作ります。
/// `Dx`とは独立していて、`Dx`の終了後や別のスレッドでも使えます。
///
/// どの関数も、`Err`を返したときは読み込み位置を変えません。
///
/// ```
/// # use dxrust_core::FileRead;
/// let mut file = FileRead::open_mem("HP=120\nこんにちは");
/// let mut hp = 0;
/// file.scanf("HP=%d\n", &mut [&mut hp])?;
/// assert_eq!(hp, 120);
/// assert_eq!(file.gets()?.as_deref(), Some("こんにちは"));
/// assert!(file.eof());
/// # Ok::<(), dxrust_core::FileError>(())
/// ```
pub struct FileRead {
    stream: Box<dyn Stream>,
    /// 読み込み元の実際の位置。失敗などで分からないときは`None`。
    stream_position: Option<u64>,
    size: u64,
    /// 利用者から見た位置。常に`size`以下。
    pub(super) position: u64,
    buffer: Vec<u8>,
    /// `buffer`の先頭の、ファイルでの位置。
    buffer_offset: u64,
    format: Option<CharCodeFormat>,
}

impl FileRead {
    /// 読み込み元から作ります。読み込み位置は先頭になります。
    ///
    /// ファイルの大きさは、この時点のものを使い続けます。
    ///
    /// # Errors
    ///
    /// 大きさを調べられないときは[`FileError::Io`]を返します。
    pub fn new(stream: impl Stream + 'static) -> Result<Self, FileError> {
        let mut stream: Box<dyn Stream> = Box::new(stream);
        let size = stream
            .seek(SeekFrom::End(0))
            .map_err(|error| FileError::io("ファイルの大きさの取得", error))?;
        Ok(Self::with_size(stream, size))
    }

    fn with_size(stream: Box<dyn Stream>, size: u64) -> Self {
        Self {
            stream,
            stream_position: None,
            size,
            position: 0,
            buffer: vec![],
            buffer_offset: 0,
            format: None,
        }
    }

    /// メモリにあるデータを、ファイルとして開きます。`FileRead_open_mem`に当たります。
    ///
    /// `Vec<u8>`、`&'static [u8]`、`Arc<[u8]>`などを、複製せずに使います。
    pub fn open_mem(file_image: impl AsRef<[u8]> + Send + 'static) -> Self {
        let size = file_image.as_ref().len() as u64;
        Self::with_size(Box::new(io::Cursor::new(file_image)), size)
    }

    /// ファイルの大きさをバイト数で返します。`FileRead_size_handle`に当たります。
    pub fn size(&self) -> u64 {
        self.size
    }

    /// 読み込み位置を、先頭からのバイト数で返します。`FileRead_tell`に当たります。
    pub fn tell(&self) -> u64 {
        self.position
    }

    /// 読み込み位置が終端にあるかを返します。`FileRead_eof`に当たります。
    pub fn eof(&self) -> bool {
        self.position == self.size
    }

    /// 読み込み位置を変え、新しい位置を返します。`FileRead_seek`に当たります。
    ///
    /// 先頭より前は先頭に、終端より後は終端に直します。
    pub fn seek(&mut self, position: SeekFrom) -> u64 {
        self.position = match position {
            SeekFrom::Start(position) => position,
            SeekFrom::End(offset) => self.size.saturating_add_signed(offset),
            SeekFrom::Current(offset) => self.position.saturating_add_signed(offset),
        }
        .min(self.size);
        self.position
    }

    /// データを読み、読んだバイト数を返します。`FileRead_read`に当たります。
    ///
    /// 終端に達しない限り、`buffer`の全体に読み込みます。
    ///
    /// # Errors
    ///
    /// 読み込みに失敗すると[`FileError::Io`]を返します。このとき`buffer`の内容は不定です。
    pub fn read(&mut self, buffer: &mut [u8]) -> Result<usize, FileError> {
        self.read_bytes(buffer).map_err(read_error)
    }

    /// 文字を読むときの形式を設定します。`FileRead_set_format`に当たります。
    ///
    /// `None`にすると、次に文字を読むときに判定します。初期値は`None`です。
    ///
    /// 判定は、先頭ではBOMを調べ、なければ読み込み位置から最大で1MiBのデータを調べます。
    /// 短い文章では誤ることがあるため、形式が分かっているときは設定してください。
    pub fn set_format(&mut self, format: Option<CharCodeFormat>) {
        self.format = format;
    }

    /// 1行を読みます。`FileRead_gets`に当たります。
    ///
    /// 改行は`\r\n`、`\n`、`\r`で、結果には含めません。先頭にある、形式に合うBOMは読み飛ばします。
    /// 読み込み位置が終端にあれば`None`を返します。
    ///
    /// # Errors
    ///
    /// - 形式を判定できないときは[`FileError::UnknownCharCodeFormat`]。
    /// - 文字として読めないデータがあるときは[`FileError::InvalidCharacter`]。
    /// - 読み込みに失敗したときは[`FileError::Io`]。
    pub fn gets(&mut self) -> Result<Option<String>, FileError> {
        self.read_text(|file, format| {
            let mut line = String::new();
            while let Some(character) = file.next_char(format)? {
                match character {
                    '\n' => break,
                    '\r' => {
                        match file.peek_char(format) {
                            Ok(Some(('\n', length))) => file.position += length,
                            // 次の行の誤りは、次の行を読むときに返す。
                            Ok(_) | Err(FileError::InvalidCharacter { .. }) => {}
                            Err(error) => return Err(error),
                        }
                        break;
                    }
                    _ => line.push(character),
                }
            }
            Ok(line)
        })
    }

    /// 1文字を読みます。`FileRead_getc`に当たります。
    ///
    /// 改行は変換しません。先頭にある、形式に合うBOMは読み飛ばします。
    /// 読み込み位置が終端にあれば`None`を返します。
    ///
    /// # Errors
    ///
    /// [`FileRead::gets`]と同じです。
    pub fn getc(&mut self) -> Result<Option<char>, FileError> {
        let character = self.read_text(|file, format| file.next_char(format))?;
        Ok(character.flatten())
    }

    /// 形式を決めて`action`を実行する。終端では`None`を返す。失敗したときは位置を元に戻す。
    pub(super) fn read_text<T>(
        &mut self,
        action: impl FnOnce(&mut Self, CharCodeFormat) -> Result<T, FileError>,
    ) -> Result<Option<T>, FileError> {
        let start = self.position;
        let result = self.begin_text().and_then(|format| {
            if self.eof() {
                return Ok(None);
            }
            action(self, format).map(Some)
        });
        if result.is_err() {
            self.position = start;
        }
        result
    }

    /// 形式を決め、先頭ならBOMを読み飛ばす。
    fn begin_text(&mut self) -> Result<CharCodeFormat, FileError> {
        let format = match self.format {
            Some(format) => format,
            // 読む文字がないため、どの形式でもよい。
            None if self.eof() => return Ok(CharCodeFormat::Utf8),
            None => {
                let format = self.detect_format()?;
                self.format = Some(format);
                format
            }
        };
        if self.position == 0 {
            self.position = detect::bom_length(format, self.peek()?) as u64;
        }
        Ok(format)
    }

    fn detect_format(&mut self) -> Result<CharCodeFormat, FileError> {
        if self.position == 0
            && let Some(format) = detect::from_bom(self.peek()?)
        {
            return Ok(format);
        }
        let remaining = self.size - self.position;
        let mut sample = vec![0; remaining.min(SAMPLE_SIZE) as usize];
        self.fill(self.position, &mut sample).map_err(read_error)?;
        detect::from_content(&sample, remaining <= SAMPLE_SIZE)
            .ok_or(FileError::UnknownCharCodeFormat)
    }

    /// 次の文字とそのバイト数を返し、位置は変えない。終端では`None`を返す。
    pub(super) fn peek_char(
        &mut self,
        format: CharCodeFormat,
    ) -> Result<Option<(char, u64)>, FileError> {
        let offset = self.position;
        let bytes = self.peek()?;
        if bytes.is_empty() {
            return Ok(None);
        }
        let (character, length) = format
            .first_char(bytes)
            .ok_or(FileError::InvalidCharacter { format, offset })?;
        Ok(Some((character, length as u64)))
    }

    fn next_char(&mut self, format: CharCodeFormat) -> Result<Option<char>, FileError> {
        let next = self.peek_char(format)?;
        Ok(next.map(|(character, length)| {
            self.position += length;
            character
        }))
    }

    /// 位置を変えずに、少なくとも4バイトを返す。終端までが4バイトより短ければ、その全体を返す。
    fn peek(&mut self) -> Result<&[u8], FileError> {
        let remaining = self.size - self.position;
        if (self.buffered().len() as u64) < remaining.min(4) {
            self.fill_buffer().map_err(read_error)?;
        }
        Ok(self.buffered())
    }

    /// 読み込み済みのデータのうち、現在の位置から後の部分。
    fn buffered(&self) -> &[u8] {
        self.position
            .checked_sub(self.buffer_offset)
            .and_then(|start| usize::try_from(start).ok())
            .and_then(|start| self.buffer.get(start..))
            .unwrap_or_default()
    }

    /// 現在の位置から`buffer`に読み込む。
    fn fill_buffer(&mut self) -> io::Result<()> {
        let mut buffer = std::mem::take(&mut self.buffer);
        let remaining = self.size - self.position;
        buffer.resize(remaining.min(BUFFER_SIZE as u64) as usize, 0);
        self.fill(self.position, &mut buffer)?;
        self.buffer = buffer;
        self.buffer_offset = self.position;
        Ok(())
    }

    fn read_bytes(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let remaining = self.size - self.position;
        let length = usize::try_from(remaining).map_or(buffer.len(), |size| size.min(buffer.len()));
        let buffer = &mut buffer[..length];

        let buffered = self.buffered();
        let copied = buffered.len().min(length);
        buffer[..copied].copy_from_slice(&buffered[..copied]);

        let start = self.position;
        self.position += copied as u64;
        let rest = &mut buffer[copied..];
        let result = if rest.is_empty() {
            Ok(())
        } else if rest.len() >= BUFFER_SIZE {
            self.fill(self.position, rest)
        } else {
            self.fill_buffer()
                .map(|()| rest.copy_from_slice(&self.buffer[..rest.len()]))
        };
        self.position = start;
        result?;
        self.position += length as u64;
        Ok(length)
    }

    /// `offset`から`buffer`の全体に読み込む。範囲は`size`以内であること。
    fn fill(&mut self, offset: u64, mut buffer: &mut [u8]) -> io::Result<()> {
        // 途中で失敗したら、読み込み元の位置は分からない。
        if self.stream_position.take() != Some(offset) {
            let position = self.stream.seek(SeekFrom::Start(offset))?;
            if position != offset {
                return Err(io::Error::other("指定した位置に移動できません"));
            }
        }
        let end = offset + buffer.len() as u64;
        while !buffer.is_empty() {
            match self.stream.read(buffer) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "データが、開いたときの大きさより短くなっています",
                    ));
                }
                Ok(length) => {
                    // 利用者が定義した読み込み元は、誤った長さを返すことがある。
                    buffer = buffer.get_mut(length..).ok_or_else(|| {
                        io::Error::other("読み込み元が、要求より大きな長さを返しました")
                    })?;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        self.stream_position = Some(end);
        Ok(())
    }

    /// 読み込み位置によらず、ファイルの全体をメモリに読み込みます。`FileRead_fullyLoad`に当たります。
    ///
    /// # Errors
    ///
    /// メモリを確保できないときと、読み込みに失敗したときは[`FileError::Io`]を返します。
    pub fn fully_load(mut self) -> Result<Vec<u8>, FileError> {
        self.position = 0;
        self.read_vec(u64::MAX).map_err(read_error)
    }

    /// 最大で`size`バイトを読む。
    pub(super) fn read_vec(&mut self, size: u64) -> io::Result<Vec<u8>> {
        let size = usize::try_from(size.min(self.size - self.position))
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        let mut data = vec![];
        data.try_reserve_exact(size)?;
        data.resize(size, 0);
        self.read_bytes(&mut data)?;
        Ok(data)
    }
}

pub(super) fn read_error(error: io::Error) -> FileError {
    FileError::io("ファイルの読み込み", error)
}

/// ほかのクレートに渡すための実装です。[`FileRead::read`]と同じ動作をします。
impl Read for FileRead {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.read_bytes(buffer)
    }
}

/// ほかのクレートに渡すための実装です。
///
/// [`FileRead::seek`]と異なり、先頭より前への移動は[`io::ErrorKind::InvalidInput`]のエラーにします。
/// 終端より後への移動は、終端に直します。
impl Seek for FileRead {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        let is_negative = match position {
            SeekFrom::Start(_) => false,
            SeekFrom::End(offset) => offset < 0 && offset.unsigned_abs() > self.size,
            SeekFrom::Current(offset) => offset < 0 && offset.unsigned_abs() > self.position,
        };
        if is_negative {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "ファイルの先頭より前には移動できません",
            ));
        }
        Ok(FileRead::seek(self, position))
    }
}

impl fmt::Debug for FileRead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileRead")
            .field("size", &self.size)
            .field("position", &self.position)
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}
