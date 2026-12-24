use std::ops::Range;

use dxrust_core::{
    ColorF,
    ColorU8,
    math::{Matrix, Quaternion, Vector},
};

use super::ChangeInfo;
use crate::ModelError;

/// ファイルの大きさの上限。DxLibは、位置を符号付きの32ビットの整数として計算する。
pub const MAX_FILE_SIZE: usize = i32::MAX as usize;

pub const FILE_TOO_LARGE: ModelError = ModelError::TooLarge {
    reason: "MV1ファイルに記録できる大きさを超えています",
};

/// ファイルの内容を、先頭から順に書く場所。
///
/// 記録できない大きさの値は、[`finish`](Self::finish)でまとめてエラーにする。
#[derive(Default)]
pub struct Writer {
    data: Vec<u8>,
    is_overflowed: bool,
}

impl Writer {
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// 書いた内容を取り出す。
    pub fn finish(self) -> Result<Vec<u8>, ModelError> {
        if self.is_overflowed || self.data.len() > MAX_FILE_SIZE {
            return Err(FILE_TOO_LARGE);
        }
        Ok(self.data)
    }

    pub fn append(&mut self, other: Self) {
        self.data.extend(other.data);
        self.is_overflowed |= other.is_overflowed;
    }

    /// 大きさが`unit`の倍数になるまで、0を書く。
    pub fn align(&mut self, unit: usize) {
        self.data.resize(self.data.len().next_multiple_of(unit), 0);
    }

    pub fn zeros(&mut self, count: usize) {
        self.data.resize(self.data.len() + count, 0);
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        self.data.extend_from_slice(bytes);
    }

    /// 終わりに0を付けた文字列を書き、位置を返す。
    pub fn string(&mut self, text: &str) -> usize {
        let offset = self.len();
        self.bytes(text.as_bytes());
        self.u8(0);
        self.align(4);
        offset
    }

    pub fn u8(&mut self, value: u8) {
        self.data.push(value);
    }

    pub fn u16(&mut self, value: u16) {
        self.bytes(&value.to_le_bytes());
    }

    pub fn u32(&mut self, value: u32) {
        self.bytes(&value.to_le_bytes());
    }

    pub fn i32(&mut self, value: i32) {
        self.bytes(&value.to_le_bytes());
    }

    pub fn f32(&mut self, value: f32) {
        self.bytes(&value.to_le_bytes());
    }

    pub fn f32s(&mut self, values: &[f32]) {
        for &value in values {
            self.f32(value);
        }
    }

    /// 真偽を、4バイトで書く。
    pub fn flag(&mut self, value: bool) {
        self.u32(value.into());
    }

    fn checked<T: Default>(&mut self, value: Option<T>) -> T {
        self.is_overflowed |= value.is_none();
        value.unwrap_or_default()
    }

    /// 個数、番号、位置を、4バイトで書く。
    pub fn size(&mut self, value: usize) {
        let value = self.checked(i32::try_from(value).ok());
        self.i32(value);
    }

    /// 個数か番号を、2バイトで書く。
    pub fn short(&mut self, value: usize) {
        let value = self.checked(u16::try_from(value).ok());
        self.u16(value);
    }

    /// 番号を、符号付きの2バイトで書く。
    pub fn signed_short(&mut self, value: usize) {
        let value = self.checked(i16::try_from(value).ok());
        self.bytes(&value.to_le_bytes());
    }

    /// 個数を、1バイトで書く。
    pub fn byte(&mut self, value: usize) {
        let value = self.checked(u8::try_from(value).ok());
        self.u8(value);
    }

    /// 番号を書く。`None`は-1で表す。
    pub fn index(&mut self, value: Option<usize>) {
        match value {
            Some(value) => self.size(value),
            None => self.i32(-1),
        }
    }

    pub fn vector(&mut self, value: Vector) {
        self.f32s(&[value.x, value.y, value.z]);
    }

    pub fn quaternion(&mut self, value: Quaternion) {
        self.f32s(&[value.x, value.y, value.z, value.w]);
    }

    /// 行と列を入れ替え、最後の行を除いて書く。
    pub fn matrix(&mut self, value: &Matrix) {
        for index in 0..12 {
            self.f32(value.m[index % 4][index / 4]);
        }
    }

    /// アニメーションのキーの行列を、最後の列を除いて書く。
    pub fn key_matrix(&mut self, value: &Matrix) {
        for index in 0..12 {
            self.f32(value.m[index / 3][index % 3]);
        }
    }

    pub fn color_f(&mut self, value: ColorF) {
        self.f32s(&[value.r, value.g, value.b, value.a]);
    }

    pub fn color_u8(&mut self, value: ColorU8) {
        self.bytes(&[value.b, value.g, value.r, value.a]);
    }

    /// 一覧の中での、前と次の構造体の位置を書く。端なら0にする。
    pub fn links(&mut self, first: usize, index: usize, count: usize, size: usize) {
        self.size(match index {
            0 => 0,
            _ => first + (index - 1) * size,
        });
        self.size(if index + 1 < count {
            first + (index + 1) * size
        } else {
            0
        });
    }

    /// 構造体の個数と、最初の構造体の位置を書く。1つもなければ、位置を0にする。
    pub fn pointed_range(&mut self, range: &Range<usize>, first: usize, size: usize) {
        self.size(range.len());
        self.size(if range.is_empty() {
            0
        } else {
            first + range.start * size
        });
    }

    pub fn change_info(&mut self, info: ChangeInfo, fill: usize) {
        self.size(info.target);
        self.size(fill);
        self.u32(info.check_bit);
        self.size(info.size);
    }
}
