use std::collections::{HashMap, hash_map::Entry};

use crate::{AddressMode, FilterMode, Texture};

/// 明るさの最大値を高さ1としたときの、隣の画素との距離。
const BUMP_NEXT_PIXEL_LENGTH: f32 = 0.1;

/// 画像の使い方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextureUse {
    Color,
    /// トゥーンのグラデーション。
    Toon,
    /// 高さを明るさで表した画像から作る、法線マップ。
    Bump,
}

/// 色とアルファの画像のパスと、使い方。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    color: Option<String>,
    alpha: Option<String>,
    texture_use: TextureUse,
}

/// モデルのテクスチャ。同じ画像は1つにまとめる。
#[derive(Default)]
pub struct Textures {
    pub textures: Vec<Texture>,
    numbers: HashMap<Key, usize>,
}

impl Textures {
    /// `name`の画像のテクスチャの番号を返す。`is_toon`は、トゥーンのグラデーションに使うか。
    pub fn add(&mut self, name: String, is_toon: bool) -> usize {
        let texture_use = if is_toon {
            TextureUse::Toon
        } else {
            TextureUse::Color
        };
        self.add_files(Some(name), None, texture_use)
    }

    /// 色かアルファの画像のテクスチャの番号を返す。名前は、色の画像のパスにする。なければ、アルファの画像のパスにする。
    pub fn add_files(
        &mut self,
        color: Option<String>,
        alpha: Option<String>,
        texture_use: TextureUse,
    ) -> usize {
        let vacant = match self.numbers.entry(Key {
            color,
            alpha,
            texture_use,
        }) {
            Entry::Occupied(entry) => return *entry.get(),
            Entry::Vacant(entry) => entry,
        };
        let Key { color, alpha, .. } = vacant.key().clone();
        let address_mode = match texture_use {
            TextureUse::Toon => AddressMode::Clamp,
            TextureUse::Color | TextureUse::Bump => AddressMode::Wrap,
        };
        let number = self.textures.len();
        self.textures.push(Texture {
            name: color
                .as_ref()
                .or(alpha.as_ref())
                .cloned()
                .unwrap_or_default(),
            color_file_path: color,
            alpha_file_path: alpha,
            bump_image_next_pixel_length: (texture_use == TextureUse::Bump)
                .then_some(BUMP_NEXT_PIXEL_LENGTH),
            address_mode_u: address_mode,
            address_mode_v: address_mode,
            filter_mode: FilterMode::Anisotropic,
            // トゥーンの描画は、180度回転した画像を使う。
            reverse: texture_use == TextureUse::Toon,
            bmp32_all_zero_alpha_to_xrgb8: true,
            scale: [1.0, 1.0],
        });
        *vacant.insert(number)
    }
}
