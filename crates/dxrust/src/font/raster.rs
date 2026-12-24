//! 字形の濃さの計算。原典の`FontCacheCharImageBltToHandle`に当たる。
//!
//! OSを呼ばず、GDIから得た画像の縮小、縁取り、画素の形式への変換だけを行う。

use dxrust_core::{BaseImage, ColorData, ColorU8, ImageError};

use super::FontImageBitDepth;

/// 指定した長さの、0で埋めた領域を作る。
pub(super) fn zeroed(len: usize) -> Result<Vec<u8>, ImageError> {
    let mut data = Vec::new();
    data.try_reserve_exact(len)
        .map_err(|_| ImageError::OutOfMemory { bytes: len })?;
    data.resize(len, 0);
    Ok(data)
}

/// GDIが描いた字形。行は上から並ぶ。
pub(super) struct Bitmap<'a> {
    pub(super) width: usize,
    /// 1行のバイト数。
    pub(super) pitch: usize,
    pub(super) data: &'a [u8],
}

impl<'a> Bitmap<'a> {
    fn rows(&self) -> impl ExactSizeIterator<Item = &'a [u8]> {
        self.data.chunks_exact(self.pitch.max(1))
    }
}

/// 画素ごとの濃さ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Coverage {
    pub(super) width: usize,
    pub(super) height: usize,
    /// 最も濃い値。1、16、64、255のどれか。
    pub(super) max: u8,
    /// `width`個ずつの行を、上から並べたもの。
    pub(super) levels: Vec<u8>,
}

impl Coverage {
    fn new(width: usize, height: usize, max: u8) -> Result<Self, ImageError> {
        let len = width
            .checked_mul(height)
            .ok_or(ImageError::OutOfMemory { bytes: usize::MAX })?;
        Ok(Self {
            width,
            height,
            max,
            levels: zeroed(len)?,
        })
    }

    /// 1画素が1ビットの画像から作る。
    pub(super) fn from_mono(bitmap: &Bitmap<'_>) -> Result<Self, ImageError> {
        let mut coverage = Self::new(bitmap.width, bitmap.rows().len(), 1)?;
        for (y, row) in bitmap.rows().enumerate() {
            for x in 0..bitmap.width {
                coverage.levels[y * bitmap.width + x] = row[x / 8] >> (7 - x % 8) & 1;
            }
        }
        Ok(coverage)
    }

    /// 1画素が1バイトの、最も濃い値が`max`の画像から作る。
    pub(super) fn from_gray(bitmap: &Bitmap<'_>, max: u8) -> Result<Self, ImageError> {
        let mut coverage = Self::new(bitmap.width, bitmap.rows().len(), max)?;
        for (y, row) in bitmap.rows().enumerate() {
            for x in 0..bitmap.width {
                coverage.levels[y * bitmap.width + x] = row[x].min(max);
            }
        }
        Ok(coverage)
    }

    /// フォントデータファイルの画像から作る。`bit16`は、16ビットの形式にするか。このとき、濃さは16段階になる。
    pub(super) fn from_file(
        bitmap: &Bitmap<'_>,
        bit_depth: FontImageBitDepth,
        bit16: bool,
    ) -> Result<Self, ImageError> {
        // 原典の、段階の数を変える表と同じ計算をする。
        let (max, level): (u8, fn(u16) -> u16) = match (bit_depth, bit16) {
            (FontImageBitDepth::Bit1, _) => return Self::from_mono(bitmap),
            (FontImageBitDepth::Bit4, true) => (16, |value| value + u16::from(value > 0)),
            (FontImageBitDepth::Bit4, false) => (64, |value| value * 64 / 15),
            (FontImageBitDepth::Bit8, true) => (16, |value| value * 16 / 255),
            (FontImageBitDepth::Bit8, false) => (255, |value| value),
        };
        let mut coverage = Self::new(bitmap.width, bitmap.rows().len(), max)?;
        for (y, row) in bitmap.rows().enumerate() {
            for x in 0..bitmap.width {
                let value = match bit_depth {
                    // 左の画素が、上位の4ビットにある。
                    FontImageBitDepth::Bit4 => row[x / 2] >> (4 - x % 2 * 4) & 0xf,
                    _ => row[x],
                };
                coverage.levels[y * bitmap.width + x] = level(value.into()) as u8;
            }
        }
        Ok(coverage)
    }

    /// 1画素が1ビットの、`scale`倍に拡大された画像を縮める。濃さは、`scale`四方の点の数から決まる。
    ///
    /// `skip_y`は、最初の行より上にある、同じ画素に入る空の行の数。
    /// `bit16`は、16ビットの形式にするか。このとき、濃さは16段階になる。
    pub(super) fn from_scaled_mono(
        bitmap: &Bitmap<'_>,
        scale: Scale,
        skip_y: usize,
        bit16: bool,
    ) -> Result<Self, ImageError> {
        let size = scale.size();
        let height = (bitmap.rows().len() + skip_y).div_ceil(size);
        let (max, level): (u8, fn(u16, Scale) -> u16) = match (bit16, scale) {
            (true, _) => (16, |count, scale| {
                count * 16 / (scale.size() * scale.size()) as u16
            }),
            (false, Scale::X4) => (64, |count, _| count * 4),
            (false, Scale::X1 | Scale::X8) => (64, |count, _| count),
            // 256個すべての点が塗られているときだけ、255に収める。
            (false, Scale::X16) => (255, |count, _| count.min(255)),
        };
        let mut coverage = Self::new(bitmap.width.div_ceil(size), height, max)?;
        let width = coverage.width;
        if width == 0 {
            return Ok(coverage);
        }
        let mut rows = bitmap.rows();
        let mut counts = Vec::new();
        counts
            .try_reserve_exact(width)
            .map_err(|_| ImageError::OutOfMemory { bytes: width * 2 })?;
        for (y, dest) in coverage.levels.chunks_exact_mut(width).enumerate() {
            counts.clear();
            counts.resize(width, 0_u16);
            let take = if y == 0 { size - skip_y } else { size };
            for row in rows.by_ref().take(take) {
                for (x, byte) in row.iter().enumerate() {
                    // 倍率は4の倍数なので、上位と下位の4ビットは、それぞれ1つの画素に入る。
                    for (x, bits) in [(x * 8, byte >> 4), (x * 8 + 4, byte & 0xf)] {
                        if let Some(count) = counts.get_mut(x / size) {
                            *count += bits.count_ones() as u16;
                        }
                    }
                }
            }
            for (dest, count) in dest.iter_mut().zip(&counts) {
                *dest = level(*count, scale) as u8;
            }
        }
        Ok(coverage)
    }

    /// 四方に`edge_size`画素の余白を付けた本体と、縁を作る。本体が最も濃い画素の縁は、0にする。
    pub(super) fn with_edge(&self, edge: &EdgePattern) -> Result<(Self, Self), ImageError> {
        let size = edge.size();
        let (width, height) = (self.width + size * 2, self.height + size * 2);
        let mut body = Self::new(width, height, self.max)?;
        let mut result = Self::new(width, height, self.max)?;
        let max = u32::from(self.max);
        for y in 0..self.height {
            for x in 0..self.width {
                let level = self.levels[y * self.width + x];
                if level == 0 {
                    continue;
                }
                body.levels[(y + size) * width + x + size] = level;
                for (row, half) in edge.halves.iter().enumerate() {
                    let start = (y + row) * width + x + size - half;
                    for (column, dest) in result.levels[start..=start + half * 2]
                        .iter_mut()
                        .enumerate()
                    {
                        // 1画素の縁では、原典と同じく、本体の画素自身を縁に数えない。
                        if size == 1 && (row, column) == (1, 1) {
                            continue;
                        }
                        // 端数を切り捨てるため、結果は重ねる順による。原典と同じ、左上からの順に重ねる。
                        let old = u32::from(*dest);
                        *dest = (old + (max - old) * u32::from(level) / max) as u8;
                    }
                }
            }
        }
        for (edge, body) in result.levels.iter_mut().zip(&body.levels) {
            if *body == self.max {
                *edge = 0;
            }
        }
        Ok((body, result))
    }

    /// 白い画像にする。濃さはアルファで表す。`premul`なら、色にもアルファを掛ける。
    ///
    /// `color_data`は、`ARGB8`、`ARGB4`、`A1R5G5B5`のどれかにする。
    pub(super) fn to_image(
        &self,
        color_data: ColorData,
        premul: bool,
    ) -> Result<BaseImage, ImageError> {
        let mut image = BaseImage::new(self.width as u32, self.height as u32, color_data)?;
        let mut pixels = [ColorU8::default(); 256];
        for (level, pixel) in pixels.iter_mut().enumerate() {
            let a = self.alpha(level);
            let color = if premul { a } else { 255 };
            *pixel = ColorU8 {
                r: color,
                g: color,
                b: color,
                a,
            };
        }
        for (y, row) in self.levels.chunks_exact(self.width).enumerate() {
            for (x, level) in row.iter().enumerate() {
                image.set_pixel(x as i32, y as i32, pixels[usize::from(*level)])?;
            }
        }
        Ok(image)
    }

    /// 濃さに当たる、8ビットのアルファ。
    fn alpha(&self, level: usize) -> u8 {
        let alpha = match self.max {
            1 => level * 255,
            // 4ビットのアルファは`level - 1`になる。
            16 => level.saturating_sub(1) * 17,
            64 => (level * 4).saturating_sub(1),
            _ => level,
        };
        alpha.min(255) as u8
    }
}

/// 字形を描くときの倍率。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Scale {
    X1,
    X4,
    X8,
    X16,
}

impl Scale {
    pub(super) const fn size(self) -> usize {
        match self {
            Self::X1 => 1,
            Self::X4 => 4,
            Self::X8 => 8,
            Self::X16 => 16,
        }
    }
}

/// 本体の1画素が、どの画素を縁にするか。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EdgePattern {
    /// 上の行から順に、中心の列から左右に何画素までを縁にするか。
    halves: Vec<usize>,
}

impl EdgePattern {
    /// `size`は、縁の太さ。1以上でなければならない。
    pub(super) fn new(size: u8) -> Result<Self, ImageError> {
        // 1から4までは、原典の表の値。1は、原典が表を使わずに書いている、周囲の8画素に当たる。
        let halves = match size {
            1 => vec![1; 3],
            2 => vec![1, 2, 2, 2, 1],
            3 => vec![0, 2, 2, 3, 2, 2, 0],
            4 => vec![2, 3, 4, 4, 4, 4, 4, 3, 2],
            _ => {
                let diameter = u32::from(size) * 2 + 1;
                let mut circle = BaseImage::new(diameter, diameter, ColorData::ARGB8)?;
                let color = ColorU8 {
                    a: 255,
                    ..Default::default()
                };
                let center = i32::from(size);
                circle.draw_circle(center, center, size.into(), color, true);
                circle
                    .color_rows()?
                    // どの行も、中心の列について対称で、途切れない。
                    .map(|row| row.iter().filter(|color| color.a != 0).count() / 2)
                    .collect()
            }
        };
        Ok(Self { halves })
    }

    pub(super) fn size(&self) -> usize {
        self.halves.len() / 2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `#`を1とする、1画素が1ビットの画像を作る。行は4バイトの倍数にする。
    fn mono(rows: &[&str]) -> (usize, Vec<u8>) {
        let width = rows[0].len();
        let pitch = width.div_ceil(8).next_multiple_of(4);
        let mut data = vec![0; pitch * rows.len()];
        for (y, row) in rows.iter().enumerate() {
            assert_eq!(row.len(), width);
            for (x, _) in row.bytes().enumerate().filter(|(_, dot)| *dot == b'#') {
                data[y * pitch + x / 8] |= 0x80 >> (x % 8);
            }
        }
        (width, data)
    }

    fn bitmap((width, data): &(usize, Vec<u8>)) -> Bitmap<'_> {
        Bitmap {
            width: *width,
            pitch: width.div_ceil(8).next_multiple_of(4),
            data,
        }
    }

    fn coverage(width: usize, max: u8, levels: &[u8]) -> Coverage {
        Coverage {
            width,
            height: levels.len() / width,
            max,
            levels: levels.to_vec(),
        }
    }

    #[test]
    fn 点の並びを濃さにする() {
        let image = mono(&["#........#", ".#.......#"]);
        let expected = [
            [1, 0, 0, 0, 0, 0, 0, 0, 0, 1],
            [0, 1, 0, 0, 0, 0, 0, 0, 0, 1],
        ];
        assert_eq!(
            Coverage::from_mono(&bitmap(&image)),
            Ok(coverage(10, 1, expected.as_flattened()))
        );
    }

    #[test]
    fn 行の余白を濃さに含めない() {
        let bitmap = Bitmap {
            width: 3,
            pitch: 4,
            data: &[0, 1, 64, 9, 32, 16, 65, 9],
        };
        assert_eq!(
            Coverage::from_gray(&bitmap, 64),
            Ok(coverage(3, 64, &[0, 1, 64, 32, 16, 64]))
        );
    }

    #[test]
    fn 縦横4倍の画像を縮める() {
        // 左上から順に、16個、3個、1個、0個、2個、1個の点を持つ、3×2画素。
        let image = mono(&[
            "#####...#.",
            "####.#....",
            "####..#...",
            "####......",
            "....#.....",
            "....#...#.",
        ]);
        for (bit16, max, unit) in [(true, 16, 1), (false, 64, 4)] {
            assert_eq!(
                Coverage::from_scaled_mono(&bitmap(&image), Scale::X4, 0, bit16),
                Ok(coverage(3, max, &[16, 3, 1, 0, 2, 1].map(|n| n * unit)))
            );
        }
    }

    #[test]
    fn 上の空の行も画素に含めて縮める() {
        // 最初の行の上に3行の空きがある。1行目だけが最初の画素に入り、残りの5行は次の2画素に分かれる。
        let image = mono(&["####", "####", "#...", "#...", "####", "##.."]);
        assert_eq!(
            Coverage::from_scaled_mono(&bitmap(&image), Scale::X4, 3, true),
            Ok(coverage(1, 16, &[4, 10, 2]))
        );
    }

    #[test]
    fn 縦横8倍と16倍の画像を縮める() {
        // 塗る点の数ごとに、縮めた1画素の濃さを確かめる。
        let shrink = |scale: Scale, count: usize, bit16| {
            let size = scale.size();
            let rows: Vec<String> = (0..size)
                .map(|y| {
                    (0..size)
                        .map(|x| if y * size + x < count { '#' } else { '.' })
                        .collect()
                })
                .collect();
            let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
            let result =
                Coverage::from_scaled_mono(&bitmap(&mono(&rows)), scale, 0, bit16).unwrap();
            assert_eq!((result.width, result.height), (1, 1));
            (result.levels[0], result.max)
        };
        for (count, level) in [(0, 0), (3, 0), (4, 1), (37, 9), (63, 15), (64, 16)] {
            assert_eq!(shrink(Scale::X8, count, true), (level, 16), "{count}個");
            assert_eq!(shrink(Scale::X8, count, false), (count as u8, 64));
        }
        for (count, level) in [(15, 0), (16, 1), (137, 8), (255, 15), (256, 16)] {
            assert_eq!(shrink(Scale::X16, count, true), (level, 16), "{count}個");
            assert_eq!(
                shrink(Scale::X16, count, false),
                (count.min(255) as u8, 255)
            );
        }
    }

    #[test]
    fn 縁の太さごとの形() {
        // 1から4までは、原典の表と、周囲の8画素。
        let rows = |size| {
            let pattern = EdgePattern::new(size).unwrap();
            assert_eq!(pattern.size(), usize::from(size));
            let row = |half: &usize| {
                let blank = ".".repeat(usize::from(size) - half);
                format!("{blank}{}{blank}", "#".repeat(half * 2 + 1))
            };
            pattern.halves.iter().map(row).collect::<Vec<_>>()
        };
        assert_eq!(rows(1), ["###", "###", "###"]);
        assert_eq!(rows(2), [".###.", "#####", "#####", "#####", ".###."]);
        assert_eq!(
            rows(3),
            [
                "...#...", ".#####.", ".#####.", "#######", ".#####.", ".#####.", "...#..."
            ]
        );
        assert_eq!(
            rows(4),
            [
                "..#####..",
                ".#######.",
                "#########",
                "#########",
                "#########",
                "#########",
                "#########",
                ".#######.",
                "..#####.."
            ]
        );
        // 5以上は、`draw_circle`が描く円。
        for size in [5, 255] {
            let diameter = u32::from(size) * 2 + 1;
            let mut circle = BaseImage::new(diameter, diameter, ColorData::ARGB8).unwrap();
            let center = i32::from(size);
            let color = ColorU8 {
                a: 1,
                ..Default::default()
            };
            circle.draw_circle(center, center, size.into(), color, true);
            for (y, row) in rows(size).iter().enumerate() {
                for (x, dot) in row.bytes().enumerate() {
                    let expected = circle.get_pixel(x as i32, y as i32).unwrap().a != 0;
                    assert_eq!(dot == b'#', expected, "({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn 縁を重ねる() {
        // 16段階の濃さ8と4の画素が、左右に並ぶ。どちらの縁にも入る画素では、
        // 0 + (16 - 0) * 8 / 16 = 8の後に、8 + (16 - 8) * 4 / 16 = 10になる。
        // 1画素の縁では、本体の画素に、自身の縁を重ねない。
        let (body, edge) = coverage(2, 16, &[8, 4])
            .with_edge(&EdgePattern::new(1).unwrap())
            .unwrap();
        assert_eq!(body, coverage(4, 16, &[0, 0, 0, 0, 0, 8, 4, 0, 0, 0, 0, 0]));
        assert_eq!(
            edge,
            coverage(4, 16, &[8, 10, 10, 4, 8, 4, 8, 4, 8, 10, 10, 4])
        );

        // 2画素の縁では、自身の縁も重ねる。
        let (_, edge) = coverage(1, 16, &[8])
            .with_edge(&EdgePattern::new(2).unwrap())
            .unwrap();
        #[rustfmt::skip]
        let expected = [
            0, 8, 8, 8, 0,
            8, 8, 8, 8, 8,
            8, 8, 8, 8, 8,
            8, 8, 8, 8, 8,
            0, 8, 8, 8, 0,
        ];
        assert_eq!(edge, coverage(5, 16, &expected));
    }

    #[test]
    fn 縁は左上から順に重ねる() {
        // 端数を切り捨てるため、3つ以上では、重ねる順で結果が変わることがある。
        let order = |levels: [u32; 3]| {
            levels
                .into_iter()
                .fold(0, |old, level| old + (16 - old) * level / 16)
        };
        // 左から順に重ねた結果だけが、ほかの順と異なる組を探す。
        let levels = (1..16)
            .flat_map(|a| (1..16).flat_map(move |b| (1..16).map(move |c| [a, b, c])))
            .find(|&[a, b, c]| {
                let others = [[c, b, a], [b, c, a]].map(order);
                !others.contains(&order([a, b, c]))
            })
            .unwrap();
        let (_, edge) = coverage(3, 16, &levels.map(|level| level as u8))
            .with_edge(&EdgePattern::new(1).unwrap())
            .unwrap();
        // 上の行の中央は、3つすべての縁に入る。
        assert_eq!(u32::from(edge.levels[2]), order(levels));
    }

    #[test]
    fn 本体が最も濃い画素の縁は0にする() {
        for max in [1, 16, 64, 255] {
            let (body, edge) = coverage(1, max, &[max])
                .with_edge(&EdgePattern::new(1).unwrap())
                .unwrap();
            let mut expected = [max; 9];
            expected[4] = 0;
            assert_eq!(edge.levels, expected);
            assert_eq!(body.levels, expected.map(|level| max - level));

            // 2画素の縁では、中央にも自身の縁が重なるが、0にする。
            let (_, edge) = coverage(1, max, &[max])
                .with_edge(&EdgePattern::new(2).unwrap())
                .unwrap();
            let mut expected = [max; 25];
            for corner_or_center in [0, 4, 12, 20, 24] {
                expected[corner_or_center] = 0;
            }
            assert_eq!(edge.levels, expected);
        }
    }

    #[test]
    fn 濃さをアルファにする() {
        let pixels = |max, levels: &[u8], color_data, premul| -> Vec<ColorU8> {
            let image = coverage(levels.len(), max, levels)
                .to_image(color_data, premul)
                .unwrap();
            assert_eq!(image.color_data(), color_data);
            (0..levels.len())
                .map(|x| image.get_pixel(x as i32, 0).unwrap())
                .collect()
        };
        for (max, levels, color_data, alphas) in [
            (1, [0, 1, 0, 1], ColorData::A1R5G5B5, [0, 255, 0, 255]),
            // 原典の`(level << 12) - 1`は、4ビットの`level - 1`になる。8ビットに広げると17倍になる。
            (16, [0, 1, 9, 16], ColorData::ARGB4, [0, 0, 136, 255]),
            // 原典の`NumConvTable`の値。
            (64, [0, 1, 33, 64], ColorData::ARGB8, [0, 3, 131, 255]),
            (255, [0, 1, 129, 255], ColorData::ARGB8, [0, 1, 129, 255]),
        ] {
            let white = |a| ColorU8 {
                r: 255,
                g: 255,
                b: 255,
                a,
            };
            assert_eq!(pixels(max, &levels, color_data, false), alphas.map(white));
            let premul = |a| ColorU8 {
                r: a,
                g: a,
                b: a,
                a,
            };
            assert_eq!(pixels(max, &levels, color_data, true), alphas.map(premul));
        }
    }
}
