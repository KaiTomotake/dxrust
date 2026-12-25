use std::cell::Cell;

use dxrust_core::{
    CharCodeError,
    CharCodeFormat,
    ColorF,
    ColorU8,
    math::{Matrix, Vector},
};

use super::layout::NEXT_OFFSET;
use crate::ModelError;

const TRUNCATED: ModelError = ModelError::corrupted("データの途中で終わっています");

/// 読む量の合計の上限を、データの大きさの何倍にするか。
///
/// 正しいファイルは、共有する部分を除いて、各部分を1回だけ読む。
const READ_LIMIT_RATIO: usize = 4;

/// 位置を指定して読むデータ。
///
/// 同じ部分を何度も参照させ、小さなファイルで大量のメモリを使わせるデータを防ぐため、読む量の合計を制限する。
pub struct File<'a> {
    data: &'a [u8],
    remaining: Cell<usize>,
}

impl<'a> File<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            remaining: Cell::new(data.len().saturating_mul(READ_LIMIT_RATIO)),
        }
    }

    /// `size`バイトを読んだものとして数える。
    pub fn charge(&self, size: usize) -> Result<(), ModelError> {
        let remaining = self
            .remaining
            .get()
            .checked_sub(size)
            .ok_or(ModelError::corrupted("同じデータを何度も参照しています"))?;
        self.remaining.set(remaining);
        Ok(())
    }

    /// `offset`から、データの終わりまでを読むカーソルを作る。
    pub fn cursor(&self, offset: usize) -> Result<Cursor<'a, '_>, ModelError> {
        Ok(Cursor {
            file: self,
            rest: self.data.get(offset..).ok_or(TRUNCATED)?,
        })
    }

    /// `offset`にある、`size`バイトの構造体を読むカーソルを作る。
    pub fn record(&self, offset: usize, size: usize) -> Result<Cursor<'a, '_>, ModelError> {
        let mut cursor = self.cursor(offset)?;
        let rest = cursor.take(size)?;
        // 大きさは数え終えたので、フィールドを読むたびには数えない。
        Ok(Cursor { file: self, rest })
    }

    /// `offset`の`u32`を、数えずに読む。
    fn peek_u32(&self, offset: usize) -> Option<u32> {
        let bytes = self.data.get(offset..)?.first_chunk()?;
        Some(u32::from_le_bytes(*bytes))
    }

    /// 次の要素への位置をたどり、`count`個の構造体の位置を順に得る。
    pub fn list(&self, first: u32, count: usize, size: usize) -> Result<List, ModelError> {
        self.check_count(count, size)?;
        let mut offsets = Vec::with_capacity(count);
        let mut offset = to_usize(first);
        for index in 0..count {
            if index > 0 {
                offset = to_usize(
                    self.peek_u32(offset.saturating_add(NEXT_OFFSET))
                        .ok_or(TRUNCATED)?,
                );
            }
            offsets.push(offset);
        }
        Ok(List { offsets })
    }

    /// `stride`バイトごとに並ぶ、`count`個の構造体の位置を順に得る。
    pub fn array(
        &self,
        first: u32,
        count: usize,
        size: usize,
        stride: usize,
    ) -> Result<List, ModelError> {
        if count > 0 && stride < size {
            return Err(ModelError::corrupted("構造体の間隔が小さすぎます"));
        }
        self.check_count(count, stride)?;
        let first = to_usize(first);
        // `count * stride`はデータの大きさ以下なので、あふれない。
        let last = first.checked_add(count * stride).ok_or(TRUNCATED)?;
        if last > self.data.len() {
            return Err(TRUNCATED);
        }
        Ok(List {
            offsets: (0..count).map(|index| first + index * stride).collect(),
        })
    }

    /// `count`個の構造体が、データに収まる大きさかを調べる。
    fn check_count(&self, count: usize, size: usize) -> Result<(), ModelError> {
        count
            .checked_mul(size)
            .filter(|&total| total <= self.data.len())
            .map(|_| ())
            .ok_or(ModelError::corrupted(
                "要素の個数が、データの大きさに合いません",
            ))
    }

    /// 構造体を指すポインターから、`list`の番号を得る。0なら`None`を返す。
    ///
    /// 指す先の構造体に記録された番号を読み、`list`のその番号の位置と一致するかを確かめる。
    pub fn index_of(
        &self,
        pointer: u32,
        list: &List,
        index_offset: usize,
        reason: &'static str,
    ) -> Result<Option<usize>, ModelError> {
        if pointer == 0 {
            return Ok(None);
        }
        let offset = to_usize(pointer);
        self.peek_u32(offset.saturating_add(index_offset))
            .map(to_usize)
            .filter(|&index| list.offsets.get(index) == Some(&offset))
            .map(Some)
            .ok_or(ModelError::Corrupted { reason })
    }

    /// `list`の中の、`pointer`にある構造体から始まる`count`個の範囲を得る。
    ///
    /// 0個のとき、DxLibは一覧の終わりを指す位置を書くことがあるので、`pointer`を確かめない。
    pub fn range_of(
        &self,
        pointer: u32,
        count: usize,
        list: &List,
        index_offset: usize,
        reason: &'static str,
    ) -> Result<std::ops::Range<usize>, ModelError> {
        if count == 0 {
            return Ok(0..0);
        }
        let first = self.index_of(pointer, list, index_offset, reason)?;
        list.range(first, count, reason)
    }

    /// `offset`から、ヌル文字の前までの文字列を読む。
    ///
    /// 読めない部分は、U+FFFDにする。名前の文字コードの誤りだけでは、読み込みを失敗させない。
    pub fn string(&self, offset: usize, format: CharCodeFormat) -> Result<String, ModelError> {
        let bytes = self.data.get(offset..).ok_or(TRUNCATED)?;
        let length = bytes.iter().position(|&byte| byte == 0).ok_or(TRUNCATED)?;
        self.charge(length + 1)?;
        decode_lossy(&bytes[..length], format)
    }
}

/// 読めない部分がある名前を、文字に直す長さの上限。
const BROKEN_NAME_MAX_SIZE: usize = 4096;

/// 読めない部分をU+FFFDにして、文字列に直す。
pub fn decode_lossy(mut bytes: &[u8], format: CharCodeFormat) -> Result<String, ModelError> {
    let mut text = String::new();
    loop {
        let offset = match format.decode(bytes) {
            Ok(rest) => {
                text.push_str(&rest);
                return Ok(text);
            }
            // 読み直しを繰り返すので、時間がかかりすぎるほど長い名前は扱わない。
            Err(_) if bytes.len() > BROKEN_NAME_MAX_SIZE => {
                return Err(ModelError::corrupted("名前を文字として読めません"));
            }
            Err(CharCodeError::InvalidSequence { offset, .. }) => offset,
            Err(_) => return Err(ModelError::corrupted("名前を文字として読めません")),
        };
        // `offset`より前は読めることが分かっている。
        text.push_str(&format.decode(&bytes[..offset]).unwrap_or_default());
        text.push(char::REPLACEMENT_CHARACTER);
        bytes = &bytes[offset + 1..];
    }
}

/// 要素を集める。メモリが足りなければ、異常終了せずにエラーを返す。
///
/// 圧縮された小さなファイルでも、頂点の数は大きくなり得るため、頂点を置く配列に使う。
pub fn try_collect<T>(
    items: impl ExactSizeIterator<Item = Result<T, ModelError>>,
) -> Result<Vec<T>, ModelError> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(items.len())
        .map_err(|_| ModelError::OutOfMemory)?;
    for item in items {
        values.push(item?);
    }
    Ok(values)
}

/// 番号の順に並んだ、構造体の位置。
pub struct List {
    offsets: Vec<usize>,
}

impl List {
    pub fn len(&self) -> usize {
        self.offsets.len()
    }

    /// `index`番目の構造体の位置を返す。
    pub fn offset(&self, index: usize) -> usize {
        self.offsets[index]
    }

    /// 等しい間隔で並ぶ一覧から、`pointer`にある構造体の番号を得る。
    pub fn position(&self, pointer: u32) -> Option<usize> {
        self.offsets.binary_search(&to_usize(pointer)).ok()
    }

    /// 構造体を1つずつ、番号とともに`read`で読む。
    pub fn read<'a, T>(
        &self,
        file: &File<'a>,
        size: usize,
        mut read: impl FnMut(usize, &mut Cursor<'a, '_>) -> Result<T, ModelError>,
    ) -> Result<Vec<T>, ModelError> {
        self.offsets
            .iter()
            .enumerate()
            .map(|(index, &offset)| read(index, &mut file.record(offset, size)?))
            .collect()
    }

    /// `index`から始まる`count`個の範囲を得る。
    pub fn range(
        &self,
        index: Option<usize>,
        count: usize,
        reason: &'static str,
    ) -> Result<std::ops::Range<usize>, ModelError> {
        let error = ModelError::Corrupted { reason };
        if count == 0 {
            return Ok(0..0);
        }
        let start = index.ok_or(error.clone())?;
        match start.checked_add(count) {
            Some(end) if end <= self.len() => Ok(start..end),
            _ => Err(error),
        }
    }
}

/// 先頭から順に読むカーソル。
pub struct Cursor<'a, 'f> {
    file: &'f File<'a>,
    rest: &'a [u8],
}

macro_rules! read_numbers {
    ($($name:ident: $type:ty,)+) => {
        $(pub fn $name(&mut self) -> Result<$type, ModelError> {
            let (head, rest) = self.rest.split_first_chunk().ok_or(TRUNCATED)?;
            self.rest = rest;
            Ok(<$type>::from_le_bytes(*head))
        })+
    };
}

impl<'a> Cursor<'a, '_> {
    read_numbers! {
        u8: u8,
        u16: u16,
        i16: i16,
        u32: u32,
        i32: i32,
        f32: f32,
    }

    /// 続くデータがないか。
    pub fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    /// `size`バイトを読み、読んだ量に数える。
    pub fn take(&mut self, size: usize) -> Result<&'a [u8], ModelError> {
        let (head, rest) = self.rest.split_at_checked(size).ok_or(TRUNCATED)?;
        self.file.charge(size)?;
        self.rest = rest;
        Ok(head)
    }

    /// `count`個の、`N`バイトの値を読む。
    pub fn array<const N: usize>(
        &mut self,
        count: usize,
    ) -> Result<impl ExactSizeIterator<Item = [u8; N]> + use<'a, N>, ModelError> {
        let (chunks, _) = self
            .take(count.checked_mul(N).ok_or(TRUNCATED)?)?
            .as_chunks();
        Ok(chunks.iter().copied())
    }

    /// 0以外なら真とする、4バイトの値を読む。
    pub fn flag(&mut self) -> Result<bool, ModelError> {
        Ok(self.u32()? != 0)
    }

    /// 0以上の個数を読む。
    pub fn count(&mut self) -> Result<usize, ModelError> {
        usize::try_from(self.i32()?).map_err(|_| ModelError::corrupted("要素の個数が負です"))
    }

    /// 番号を列挙型にする。
    pub fn code<T>(
        &mut self,
        convert: impl FnOnce(u32) -> Option<T>,
        reason: &'static str,
    ) -> Result<T, ModelError> {
        convert(self.u32()?).ok_or(ModelError::Corrupted { reason })
    }

    pub fn floats<const N: usize>(&mut self) -> Result<[f32; N], ModelError> {
        let mut values = [0.0; N];
        for value in &mut values {
            *value = self.f32()?;
        }
        Ok(values)
    }

    pub fn vector(&mut self) -> Result<Vector, ModelError> {
        self.floats().map(to_vector)
    }

    pub fn color_f(&mut self) -> Result<ColorF, ModelError> {
        let [r, g, b, a] = self.floats()?;
        Ok(ColorF::new(r, g, b, a))
    }

    /// 使わないフィールドを読み飛ばす。
    pub fn skip(&mut self, size: usize) -> Result<(), ModelError> {
        self.rest = self.rest.get(size..).ok_or(TRUNCATED)?;
        Ok(())
    }
}

/// 32ビット以上の環境だけを対象にするため、値は変わらない。
pub fn to_usize(value: u32) -> usize {
    value as usize
}

pub fn to_vector([x, y, z]: [f32; 3]) -> Vector {
    Vector::new(x, y, z)
}

pub fn to_color(bytes: [u8; 4]) -> ColorU8 {
    let [b, g, r, a] = bytes;
    ColorU8::new(r, g, b, a)
}

/// 列ごとに並んだ、最後の列を省いた行列を戻す。
pub fn to_matrix(elements: [f32; 12]) -> Matrix {
    let mut matrix = Matrix::IDENTITY;
    for (index, element) in elements.into_iter().enumerate() {
        matrix.m[index % 4][index / 4] = element;
    }
    matrix
}

/// 最後の列を除いて並べた、アニメーションのキーの行列にする。
///
/// ほかの行列の[`to_matrix`]とは、行と列の並びが逆になる。
pub fn to_key_matrix(elements: [f32; 12]) -> Matrix {
    let mut matrix = Matrix::IDENTITY;
    for (index, element) in elements.into_iter().enumerate() {
        matrix.m[index / 3][index % 3] = element;
    }
    matrix
}

/// 4バイトずつに分け、`f32`にする。
pub fn to_floats<const N: usize>(bytes: &[u8]) -> [f32; N] {
    let (chunks, _) = bytes.as_chunks();
    std::array::from_fn(|index| f32::from_le_bytes(chunks[index]))
}

/// 2バイトずつに分け、`u16`にする。
pub fn to_u16s<const N: usize>(bytes: &[u8]) -> [u16; N] {
    let (chunks, _) = bytes.as_chunks();
    std::array::from_fn(|index| u16::from_le_bytes(chunks[index]))
}
