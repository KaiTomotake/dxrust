//! スペクトルの包絡線(仕様の6章と7章)。

use std::f64::consts::PI;

use dxrust_core::SoundDataError;

use super::{
    TRUNCATED_SETUP,
    bits::{BitReader, ilog},
    codebook::Codebook,
    invalid,
    spend,
};

/// デシベルの値を、自然対数で表した振幅に変える係数。仕様で決められた桁数で書く。
const NEPER_PER_DECIBEL: f64 = 0.115_129_25;

/// 包絡線の設定。
pub(super) enum Floor {
    Lsp(LspFloor),
    Line(LineFloor),
}

impl Floor {
    pub fn read(
        bits: &mut BitReader,
        books: &[Codebook],
        block_sizes: [usize; 2],
        budget: &mut usize,
    ) -> Result<Self, SoundDataError> {
        match bits.read(16).ok_or(TRUNCATED_SETUP)? {
            0 => LspFloor::read(bits, books, block_sizes, budget).map(Self::Lsp),
            1 => LineFloor::read(bits, books).map(Self::Line),
            _ => Err(invalid("floorの種類が不正です")),
        }
    }

    /// パケットから読んだ包絡線を`curve`に書き込む。`curve`の長さは、ブロックの大きさの半分。
    ///
    /// 音のないチャンネルでは`None`を返す。その場合の`curve`の内容は決まっていない。
    pub fn decode(
        &self,
        bits: &mut BitReader,
        books: &[Codebook],
        is_long: bool,
        curve: &mut [f32],
    ) -> Option<()> {
        match self {
            Self::Lsp(floor) => floor.decode(bits, books, is_long, curve),
            Self::Line(floor) => floor.decode(bits, books, curve),
        }
    }
}

/// 線スペクトル対による包絡線。仕様の`floor 0`。
pub(super) struct LspFloor {
    order: usize,
    amplitude_bits: u32,
    amplitude_offset: f64,
    books: Vec<usize>,
    /// 短いブロックと長いブロックの、周波数ごとのバーク尺度の番号。
    maps: [Vec<u16>; 2],
    bark_map_size: u16,
}

impl LspFloor {
    fn read(
        bits: &mut BitReader,
        books: &[Codebook],
        block_sizes: [usize; 2],
        budget: &mut usize,
    ) -> Result<Self, SoundDataError> {
        let mut read = |count| bits.read(count).ok_or(TRUNCATED_SETUP);
        let order = read(8)? as usize;
        let rate = read(16)?;
        let bark_map_size = read(16)? as u16;
        let amplitude_bits = read(6)?;
        let amplitude_offset = read(8)?.into();
        let book_count = read(4)? + 1;
        let used_books = (0..book_count)
            .map(|_| read(8).map(|book| book as usize))
            .collect::<Result<Vec<_>, _>>()?;
        if order == 0 || rate == 0 || bark_map_size == 0 {
            return Err(invalid("floor 0の設定が不正です"));
        }
        if !used_books
            .iter()
            .all(|&book| books.get(book).is_some_and(Codebook::has_vectors))
        {
            return Err(invalid("floor 0の符号表が不正です"));
        }
        spend(budget, block_sizes.iter().map(|size| size / 2).sum())?;
        let nyquist = f64::from(rate) / 2.0;
        let map = |size: usize| {
            let len = size / 2;
            (0..len)
                .map(|index| {
                    let frequency = nyquist * index as f64 / len as f64;
                    let position = bark(frequency) * f64::from(bark_map_size) / bark(nyquist);
                    (position as u16).min(bark_map_size - 1)
                })
                .collect()
        };
        Ok(Self {
            order,
            amplitude_bits,
            amplitude_offset,
            books: used_books,
            maps: block_sizes.map(map),
            bark_map_size,
        })
    }

    fn decode(
        &self,
        bits: &mut BitReader,
        books: &[Codebook],
        is_long: bool,
        curve: &mut [f32],
    ) -> Option<()> {
        // 設定では63ビットまで指定できるが、続きのビットは上位に当たる。
        let low = bits.read(self.amplitude_bits.min(32))?;
        let high = bits.read(self.amplitude_bits.saturating_sub(32))?;
        let amplitude = u64::from(high) << 32 | u64::from(low);
        if amplitude == 0 {
            return None;
        }
        let book = bits.read(ilog(self.books.len() as u32))? as usize;
        let book = &books[*self.books.get(book)?];
        let mut cosines: Vec<f64> = Vec::with_capacity(self.order);
        let mut last = 0.0;
        while cosines.len() < self.order {
            let base = last;
            // 最後のベクトルの、次数を超える分は使わない。
            let rest = self.order - cosines.len();
            for &value in book.decode_vector(bits)?.iter().take(rest) {
                last = base + value;
                cosines.push(f64::from(last).cos());
            }
        }

        let max = ((1_u64 << self.amplitude_bits) - 1) as f64;
        let level = amplitude as f64 * self.amplitude_offset / max;
        let mut previous = None;
        let mut value = 0.0;
        for (output, &index) in curve.iter_mut().zip(&self.maps[usize::from(is_long)]) {
            if previous != Some(index) {
                previous = Some(index);
                let cos = (PI * f64::from(index) / f64::from(self.bark_map_size)).cos();
                let decibel = level / lsp_power(&cosines, cos).sqrt() - self.amplitude_offset;
                value = (NEPER_PER_DECIBEL * decibel).exp() as f32;
            }
            *output = value;
        }
        Some(())
    }
}

/// 周波数の余弦が`cos`の点での、仕様の`p + q`。
fn lsp_power(cosines: &[f64], cos: f64) -> f64 {
    let product = |start: usize| -> f64 {
        cosines[start..]
            .iter()
            .step_by(2)
            .map(|value| 4.0 * (value - cos).powi(2))
            .product()
    };
    let (p, q) = if cosines.len() % 2 == 1 {
        (1.0 - cos * cos, 0.25)
    } else {
        ((1.0 - cos) / 2.0, (1.0 + cos) / 2.0)
    };
    p * product(1) + q * product(0)
}

fn bark(frequency: f64) -> f64 {
    13.1 * (0.000_74 * frequency).atan()
        + 2.24 * (0.000_000_018_5 * frequency * frequency).atan()
        + 0.0001 * frequency
}

/// 折れ線による包絡線。仕様の`floor 1`。
pub(super) struct LineFloor {
    /// 区分ごとの、`classes`の番号。
    partitions: Vec<usize>,
    classes: Vec<LineClass>,
    multiplier: i32,
    points: Vec<LinePoint>,
    /// `points`の番号を、横の位置の順に並べたもの。
    sorted: Vec<usize>,
}

struct LineClass {
    dimensions: usize,
    subclass_bits: u32,
    /// `subclass_bits`が0なら使わない。
    master_book: usize,
    /// 下位の分類ごとの符号表。`None`なら値は0。
    books: Vec<Option<usize>>,
}

struct LinePoint {
    x: i32,
    /// この点より前にある点のうち、左右で最も近い点の番号。
    neighbors: [usize; 2],
}

/// 折れ線の点の最大の数。
const MAX_LINE_POINTS: usize = 65;

impl LineFloor {
    fn read(bits: &mut BitReader, books: &[Codebook]) -> Result<Self, SoundDataError> {
        let mut read = |count| bits.read(count).ok_or(TRUNCATED_SETUP);
        let check = |book: usize| {
            if book < books.len() {
                Ok(book)
            } else {
                Err(invalid("floor 1の符号表がありません"))
            }
        };
        let partition_count = read(5)?;
        let partitions = (0..partition_count)
            .map(|_| read(4).map(|class| class as usize))
            .collect::<Result<Vec<_>, _>>()?;
        let class_count = partitions.iter().max().map_or(0, |max| max + 1);
        let mut classes = Vec::with_capacity(class_count);
        for _ in 0..class_count {
            let dimensions = read(3)? as usize + 1;
            let subclass_bits = read(2)?;
            let master_book = if subclass_bits > 0 {
                check(read(8)? as usize)?
            } else {
                0
            };
            let books = (0..1 << subclass_bits)
                .map(|_| match read(8)? {
                    0 => Ok(None),
                    book => check(book as usize - 1).map(Some),
                })
                .collect::<Result<_, _>>()?;
            classes.push(LineClass {
                dimensions,
                subclass_bits,
                master_book,
                books,
            });
        }
        let multiplier = read(2)? as i32 + 1;
        let range_bits = read(4)?;
        let mut positions = vec![0, 1 << range_bits];
        for &class in &partitions {
            for _ in 0..classes[class].dimensions {
                positions.push(read(range_bits)? as i32);
            }
        }
        if positions.len() > MAX_LINE_POINTS {
            return Err(invalid("floor 1の点が多すぎます"));
        }

        let mut sorted: Vec<usize> = (0..positions.len()).collect();
        sorted.sort_unstable_by_key(|&index| positions[index]);
        if sorted
            .windows(2)
            .any(|pair| positions[pair[0]] == positions[pair[1]])
        {
            return Err(invalid("floor 1の点の位置が重なっています"));
        }
        let points = positions
            .iter()
            .enumerate()
            .map(|(index, &x)| {
                // 最初の2つの点は範囲の両端なので、3つ目からは必ず見つかる。
                let earlier = || (0..index).map(|other| (positions[other], other));
                let low = earlier().filter(|other| other.0 < x).max();
                let high = earlier().filter(|other| other.0 > x).min();
                LinePoint {
                    x,
                    neighbors: [low, high].map(|other| other.map_or(0, |other| other.1)),
                }
            })
            .collect();
        Ok(Self {
            partitions,
            classes,
            multiplier,
            points,
            sorted,
        })
    }

    fn decode(&self, bits: &mut BitReader, books: &[Codebook], curve: &mut [f32]) -> Option<()> {
        if !bits.flag()? {
            return None;
        }
        // 縦の位置が取る値の数。
        let range = [256, 128, 86, 64][self.multiplier as usize - 1];
        let mut heights = [0_i32; MAX_LINE_POINTS];
        let end_bits = ilog(range as u32 - 1);
        heights[0] = bits.read(end_bits)? as i32;
        heights[1] = bits.read(end_bits)? as i32;
        let mut rest = &mut heights[2..];
        for &class in &self.partitions {
            let class = &self.classes[class];
            let (now, next) = rest.split_at_mut(class.dimensions);
            rest = next;
            let mut subclasses = if class.subclass_bits > 0 {
                books[class.master_book].decode(bits)?
            } else {
                0
            };
            for height in now {
                let subclass = subclasses as usize & (class.books.len() - 1);
                subclasses >>= class.subclass_bits;
                if let Some(book) = class.books[subclass] {
                    *height = books[book].decode(bits)? as i32;
                }
            }
        }

        let used = self.unwrap_heights(&mut heights, range);
        self.draw(&heights, &used, curve);
        Some(())
    }

    /// 予測との差を、実際の高さに直す。線を引くときに使う点を返す。
    fn unwrap_heights(
        &self,
        heights: &mut [i32; MAX_LINE_POINTS],
        range: i32,
    ) -> [bool; MAX_LINE_POINTS] {
        let mut used = [false; MAX_LINE_POINTS];
        used[..2].fill(true);
        // 正しいデータは範囲を超えない。
        for height in &mut heights[..2] {
            *height = (*height).min(range - 1);
        }
        for (index, point) in self.points.iter().enumerate().skip(2) {
            let [low, high] = point.neighbors;
            let predicted = interpolate(
                (self.points[low].x, heights[low]),
                (self.points[high].x, heights[high]),
                point.x,
            );
            let difference = heights[index];
            let above = range - predicted;
            let below = predicted;
            let height = if difference == 0 {
                predicted
            } else {
                for used_index in [low, high, index] {
                    used[used_index] = true;
                }
                if difference >= above.min(below) * 2 {
                    if above > below {
                        difference - below + predicted
                    } else {
                        predicted - difference + above - 1
                    }
                } else if difference % 2 == 1 {
                    predicted - (difference + 1) / 2
                } else {
                    predicted + difference / 2
                }
            };
            heights[index] = height.clamp(0, range - 1);
        }
        used
    }

    fn draw(
        &self,
        heights: &[i32; MAX_LINE_POINTS],
        used: &[bool; MAX_LINE_POINTS],
        curve: &mut [f32],
    ) {
        let mut from = (0, heights[0] * self.multiplier);
        for &index in &self.sorted[1..] {
            if used[index] {
                let to = (self.points[index].x, heights[index] * self.multiplier);
                draw_line(from, to, curve);
                from = to;
            }
        }
        if let Some(rest) = curve.get_mut(from.0 as usize..) {
            rest.fill(INVERSE_DECIBEL[from.1 as usize]);
        }
    }
}

/// 2つの点を結ぶ線の、`x`での高さ。仕様の`render_point`。
fn interpolate((x0, y0): (i32, i32), (x1, y1): (i32, i32), x: i32) -> i32 {
    // 除算は0に向けて丸める。
    y0 + (y1 - y0) * (x - x0) / (x1 - x0)
}

/// 線を引き、振幅に直して`curve`に書き込む。終わりの点は含まない。仕様の`render_line`。
fn draw_line((x0, y0): (i32, i32), (x1, y1): (i32, i32), curve: &mut [f32]) {
    let width = x1 - x0;
    let height = y1 - y0;
    let base = height / width;
    let step = height.signum();
    let remainder = height.abs() - base.abs() * width;
    let mut y = y0;
    let mut error = 0;
    for output in curve.iter_mut().take(x1 as usize).skip(x0 as usize) {
        *output = INVERSE_DECIBEL[y as usize];
        y += base;
        error += remainder;
        if error >= width {
            error -= width;
            y += step;
        }
    }
}

/// 高さに対応する振幅。仕様の`floor1_inverse_dB_table`。
///
/// 番号が1つ増えるごとに140/256デシベル上がり、最後が1になる。仕様の表は、この値を8桁に丸めたもの。
static INVERSE_DECIBEL: std::sync::LazyLock<[f32; 256]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|index| {
        let decibel = (index as f64 - 255.0) * 140.0 / 256.0;
        (NEPER_PER_DECIBEL * decibel).exp() as f32
    })
});
