use std::fmt;

use super::{
    header::Identification,
    layout::{BLOCK_SIZE, Layout},
};

/// 復号した1つのフレームの、表示する範囲の画像です。
#[derive(Debug, Clone, Copy)]
pub struct TheoraFrame<'a> {
    planes: [YuvPlane<'a>; 3],
    /// 色差の面の画素の、輝度の画素に対する横と縦の間引きと、端の位置のずれ。
    chroma: [ChromaAxis; 2],
    first_frame: u64,
}

/// 1つの向きでの、輝度の画素と色差の画素の対応。
#[derive(Debug, Clone, Copy)]
struct ChromaAxis {
    is_half: bool,
    /// 表示する範囲が、2つの輝度の画素の組の途中から始まる。
    starts_at_second: bool,
}

/// 1つの色成分の面です。1画素は1バイトです。
#[derive(Clone, Copy)]
pub struct YuvPlane<'a> {
    /// 1番下の行の左端から始まる。行は下から上へ並ぶ。
    data: &'a [u8],
    pitch: usize,
    width: usize,
    height: usize,
}

impl<'a> TheoraFrame<'a> {
    pub(super) fn new(
        header: &Identification,
        layout: &Layout,
        image: &'a [u8],
        first_frame: u64,
    ) -> Self {
        let halves = header.info.pixel_format.halves();
        let size = [header.info.width, header.info.height];
        let mut index = 0;
        let planes = layout.planes.map(|plane| {
            let is_chroma = index > 0;
            index += 1;
            // 表示する範囲の、面の中での始まりと長さ。輝度の画素に対応する画素を、すべて含める。
            let [[left, width], [bottom, height]] = [0, 1].map(|axis| {
                let shift = u32::from(is_chroma && halves[axis]);
                let start = header.offset[axis] >> shift;
                let last = (header.offset[axis] + size[axis] - 1) >> shift;
                [start as usize, (last - start) as usize + 1]
            });
            debug_assert!(bottom + height <= plane.rows * BLOCK_SIZE);
            YuvPlane {
                data: &image[plane.pixels()][bottom * plane.width + left..],
                pitch: plane.width,
                width,
                height,
            }
        });
        // 縦は上から数えるため、上の端が組の途中にあるかを調べる。
        let top = header.offset[1] + size[1];
        let starts = [header.offset[0] % 2 == 1, top % 2 == 1];
        Self {
            planes,
            chroma: [0, 1].map(|axis| ChromaAxis {
                is_half: halves[axis],
                starts_at_second: starts[axis],
            }),
            first_frame,
        }
    }

    /// 輝度(Y')の面を返します。
    pub fn y(&self) -> YuvPlane<'a> {
        self.planes[0]
    }

    /// 青の色差(Cb)の面を返します。
    pub fn u(&self) -> YuvPlane<'a> {
        self.planes[1]
    }

    /// 赤の色差(Cr)の面を返します。
    pub fn v(&self) -> YuvPlane<'a> {
        self.planes[2]
    }

    /// 輝度の面の画素に対応する、色差の面の画素の位置を返します。
    ///
    /// 色差の面を間引く形式でも、ちょうど半分の位置になるとは限りません。表示する範囲が、符号化した画像の奇数の位置から
    /// 始まることがあるためです。
    pub fn chroma_position(&self, x: usize, y: usize) -> (usize, usize) {
        let [horizontal, vertical] = self.chroma;
        (horizontal.position(x), vertical.position(y))
    }

    /// この画像が最初に現れるフレームの番号を返します。
    ///
    /// 前のフレームから画像が変わらない間は、同じ番号を返します。
    pub fn first_frame(&self) -> u64 {
        self.first_frame
    }
}

impl ChromaAxis {
    fn position(self, luma: usize) -> usize {
        if self.is_half {
            // あふれないように、2で割ってから端数を加える。
            luma / 2 + usize::from(self.starts_at_second) * (luma % 2)
        } else {
            luma
        }
    }
}

impl<'a> YuvPlane<'a> {
    /// 幅を返します。
    pub fn width(&self) -> usize {
        self.width
    }

    /// 高さを返します。
    pub fn height(&self) -> usize {
        self.height
    }

    /// 行を、上から順に返します。1つの行の長さは幅と同じです。
    pub fn rows(&self) -> impl DoubleEndedIterator<Item = &'a [u8]> + ExactSizeIterator + use<'a> {
        let Self {
            data,
            pitch,
            width,
            height,
        } = *self;
        (0..height)
            .rev()
            .map(move |row| &data[row * pitch..][..width])
    }

    /// 上から`y`行目を返す。
    pub(super) fn row(&self, y: usize) -> &'a [u8] {
        &self.data[(self.height - 1 - y) * self.pitch..][..self.width]
    }
}

impl fmt::Debug for YuvPlane<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("YuvPlane")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}
