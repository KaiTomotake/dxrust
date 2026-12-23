use super::ImageFileError;

/// ファイルの形式の名前を持ち、データが足りなければ`Truncated`を返すカーソル。
#[derive(Clone)]
pub(super) struct Reader<'a> {
    format: &'static str,
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(format: &'static str, data: &'a [u8]) -> Self {
        Self { format, rest: data }
    }

    /// `data`の`offset`バイト目から読む。
    pub fn at(
        format: &'static str,
        data: &'a [u8],
        offset: impl TryInto<usize>,
    ) -> Result<Self, ImageFileError> {
        let rest = offset.try_into().ok().and_then(|offset| data.get(offset..));
        Ok(Self {
            format,
            rest: rest.ok_or(ImageFileError::Truncated { format })?,
        })
    }

    /// まだ読んでいない、全てのデータ。
    pub fn rest(&self) -> &'a [u8] {
        self.rest
    }

    pub fn take(&mut self, len: usize) -> Result<&'a [u8], ImageFileError> {
        let (head, rest) = self.rest.split_at_checked(len).ok_or(self.truncated())?;
        self.rest = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], ImageFileError> {
        let (head, rest) = self.rest.split_first_chunk().ok_or(self.truncated())?;
        self.rest = rest;
        Ok(*head)
    }

    pub fn u8(&mut self) -> Result<u8, ImageFileError> {
        self.array().map(u8::from_le_bytes)
    }

    pub fn u16(&mut self) -> Result<u16, ImageFileError> {
        self.array().map(u16::from_le_bytes)
    }

    pub fn u32(&mut self) -> Result<u32, ImageFileError> {
        self.array().map(u32::from_le_bytes)
    }

    pub fn u64(&mut self) -> Result<u64, ImageFileError> {
        self.array().map(u64::from_le_bytes)
    }

    pub fn truncated(&self) -> ImageFileError {
        ImageFileError::Truncated {
            format: self.format,
        }
    }
}
