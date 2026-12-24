//! MV1の内容を、`DxModelFile.h`の構造体の定義から直接組み立て、読み取る道具です。
//!
//! 実装の書き出しと読み込みの処理は使いません。
#![allow(dead_code)]

pub mod sample;

use std::{collections::HashMap, sync::LazyLock};

use dxrust_core::{ColorF, ColorU8, dxa_decode, math::Vector};

use crate::bytes;

struct Layout {
    size: usize,
    fields: HashMap<&'static str, usize>,
}

static LAYOUTS: LazyLock<HashMap<&str, Layout>> = LazyLock::new(|| {
    let mut layouts = HashMap::new();
    let mut current = "";
    for line in include_str!("layout.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
    {
        let (name, value) = line.trim_start().split_once(' ').unwrap();
        let value = value.parse().unwrap();
        if line.starts_with(' ') {
            let layout: &mut Layout = layouts.get_mut(current).unwrap();
            layout.fields.insert(name, value);
        } else {
            current = name;
            layouts.insert(
                name,
                Layout {
                    size: value,
                    fields: HashMap::new(),
                },
            );
        }
    }
    layouts
});

pub fn size_of(name: &str) -> usize {
    LAYOUTS[name].size
}

/// 構造体の種類と、ファイルの先頭からの位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct At {
    pub name: &'static str,
    pub offset: usize,
}

pub const HEADER: At = At {
    name: "MV1MODEL_FILEHEADER_F1",
    offset: 0,
};

impl At {
    pub fn field(self, field: &str) -> usize {
        let layout = &LAYOUTS[self.name];
        let offset = layout.fields.get(field);
        self.offset + offset.unwrap_or_else(|| panic!("{}に{field}はない", self.name))
    }

    /// 構造体の配列のフィールドの、`index`番目。
    pub fn sub(self, field: &str, index: usize, name: &'static str) -> Self {
        Self {
            name,
            offset: self.field(field) + index * size_of(name),
        }
    }
}

/// フィールドに書ける値。
pub trait Value: Copy {
    fn put(self, data: &mut Vec<u8>);
}

macro_rules! impl_value {
    ($($type:ty),*) => {$(
        impl Value for $type {
            fn put(self, data: &mut Vec<u8>) {
                data.extend(self.to_le_bytes());
            }
        }
    )*};
}
impl_value!(u8, i8, u16, i16, u32, i32, f32);

impl<T: Value, const N: usize> Value for [T; N] {
    fn put(self, data: &mut Vec<u8>) {
        for value in self {
            value.put(data);
        }
    }
}

impl Value for ColorF {
    fn put(self, data: &mut Vec<u8>) {
        [self.r, self.g, self.b, self.a].put(data);
    }
}

impl Value for Vector {
    fn put(self, data: &mut Vec<u8>) {
        [self.x, self.y, self.z].put(data);
    }
}

impl Value for ColorU8 {
    fn put(self, data: &mut Vec<u8>) {
        [self.b, self.g, self.r, self.a].put(data);
    }
}

/// 圧縮する前のMV1の内容。
#[derive(Clone)]
pub struct Image {
    pub data: Vec<u8>,
    strings: Vec<u8>,
}

impl Image {
    pub fn new() -> Self {
        let mut data = b"MV11".to_vec();
        data.resize(size_of(HEADER.name), 0);
        let mut image = Self {
            data,
            strings: vec![0; 4],
        };
        image.set(HEADER, "IsStringUTF8", 1_u8);
        image
    }

    /// 保存されたファイルを開く。
    pub fn open(file: &[u8]) -> Self {
        assert_eq!(&file[..4], b"MV11");
        let mut data = b"MV11".to_vec();
        data.extend(dxa_decode(&file[4..]).unwrap());
        Self {
            data,
            strings: Vec::new(),
        }
    }

    pub fn alloc(&mut self, name: &'static str, count: usize) -> Vec<At> {
        let start = self.data.len();
        self.data.resize(start + size_of(name) * count, 0);
        (0..count)
            .map(|index| At {
                name,
                offset: start + index * size_of(name),
            })
            .collect()
    }

    /// 前後の要素への位置と番号を書き、ヘッダーなどの個数と先頭を書く。
    pub fn alloc_list(
        &mut self,
        owner: At,
        [num_field, first_field]: [&str; 2],
        name: &'static str,
        count: usize,
    ) -> Vec<At> {
        let list = self.alloc(name, count);
        self.set(owner, num_field, count as u32);
        self.set(
            owner,
            first_field,
            list.first().map_or(0, |at| at.offset as u32),
        );
        for (index, &at) in list.iter().enumerate() {
            if index > 0 {
                self.set(at, "DimPrev", list[index - 1].offset as u32);
            }
            if let Some(next) = list.get(index + 1) {
                self.set(at, "DimNext", next.offset as u32);
            }
            self.set(at, "Index", index as u32);
        }
        list
    }

    pub fn set(&mut self, at: At, field: &str, value: impl Value) {
        let mut bytes = Vec::new();
        value.put(&mut bytes);
        let offset = at.field(field);
        self.data[offset..offset + bytes.len()].copy_from_slice(&bytes);
    }

    pub fn point(&mut self, at: At, field: &str, target: At) {
        self.set(at, field, target.offset as u32);
    }

    /// 構造体の外のデータを加え、位置を返す。
    pub fn push(&mut self, bytes: &[u8]) -> u32 {
        let offset = self.data.len() as u32;
        self.data.extend(bytes);
        offset
    }

    pub fn set_string(&mut self, at: At, field: &str, text: &[u8]) {
        let offset = self.strings.len() as u32;
        self.strings.extend(text);
        self.strings.push(0);
        self.set(at, field, offset);
    }

    /// 文字列を加えて圧縮し、ファイルの内容にする。
    pub fn finish(&self) -> Vec<u8> {
        let mut image = self.clone();
        let strings = std::mem::take(&mut image.strings);
        image.set(HEADER, "StringSize", strings.len() as u32);
        let offset = image.push(&strings);
        image.set(HEADER, "StringBuffer", offset);
        pack(&image.data)
    }

    pub fn u8(&self, at: At, field: &str) -> u8 {
        self.data[at.field(field)]
    }

    pub fn u16(&self, at: At, field: &str) -> u16 {
        self.u16_at(at.field(field))
    }

    pub fn u16_at(&self, offset: usize) -> u16 {
        u16::from_le_bytes(self.data[offset..offset + 2].try_into().unwrap())
    }

    pub fn u32(&self, at: At, field: &str) -> u32 {
        self.u32_at(at.field(field))
    }

    pub fn u32_at(&self, offset: usize) -> u32 {
        u32::from_le_bytes(self.data[offset..offset + 4].try_into().unwrap())
    }

    pub fn i32(&self, at: At, field: &str) -> i32 {
        self.u32(at, field) as i32
    }

    pub fn floats<const N: usize>(&self, at: At, field: &str) -> [f32; N] {
        self.floats_at(at.field(field))
    }

    pub fn floats_at<const N: usize>(&self, offset: usize) -> [f32; N] {
        std::array::from_fn(|index| f32::from_bits(self.u32_at(offset + index * 4)))
    }

    /// 書き出しは文字列をUTF-8で記録する。
    pub fn text(&self, at: At, field: &str) -> String {
        let start = (self.u32(HEADER, "StringBuffer") + self.u32(at, field)) as usize;
        let len = self.data[start..]
            .iter()
            .position(|&byte| byte == 0)
            .unwrap();
        String::from_utf8(self.data[start..start + len].to_vec()).unwrap()
    }

    /// 前後の要素への位置と番号を確かめながら、一覧をたどる。
    pub fn list(&self, owner: At, fields: [&str; 2], name: &'static str) -> Vec<At> {
        let count = self.u32(owner, fields[0]);
        let mut offset = self.u32(owner, fields[1]);
        let mut previous = 0;
        let list = (0..count)
            .map(|index| {
                let at = At {
                    name,
                    offset: offset as usize,
                };
                assert_eq!(self.u32(at, "DimPrev"), previous);
                assert_eq!(self.u32(at, "Index"), index);
                previous = offset;
                offset = self.u32(at, "DimNext");
                at
            })
            .collect::<Vec<_>>();
        if count > 0 {
            assert_eq!(offset, 0);
        }
        list
    }
}

/// 圧縮の形式に従い、一致を使わずにそのまま並べて、ファイルの内容にする。
pub fn pack(data: &[u8]) -> Vec<u8> {
    const KEY_CODE: u8 = 0xe7;
    let (magic, body) = data.split_at(4);
    let mut encoded = Vec::with_capacity(body.len() + 100);
    for &byte in body {
        encoded.push(byte);
        // 一致を表す値と同じ値は、2つ続けて表す。
        if byte == KEY_CODE {
            encoded.push(byte);
        }
    }
    let mut file = magic.to_vec();
    file.extend(bytes![
        body.len() as u32,
        encoded.len() as u32 + 9,
        KEY_CODE
    ]);
    file.extend(encoded);
    file
}
