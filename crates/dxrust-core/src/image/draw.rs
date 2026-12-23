use std::ops::Range;

use super::{BaseImage, ImageDataMut, ImageError, no_shave};
use crate::{ColorU8, Rect, color::Component};

impl<D: ImageDataMut> BaseImage<D> {
    /// 全体を1つの色で塗りつぶします。
    ///
    /// パレットを持つ形式では、最も近い色の番号で塗ります。番号を指定するには、
    /// [`fill_rect_pal_code`](Self::fill_rect_pal_code)を使います。
    #[doc(alias = "FillBaseImage")]
    #[doc(alias = "FillSoftImage")]
    pub fn fill(&mut self, color: ColorU8) {
        self.fill_rect(self.rect(), color);
    }

    /// `rect`の内側を1つの色で塗りつぶします。
    ///
    /// イメージからはみ出した部分は無視します。
    #[doc(alias = "FillRectBaseImage")]
    pub fn fill_rect(&mut self, rect: Rect, color: ColorU8) {
        let (bytes, len) = self.pixel_bytes(color);
        self.fill_bytes(rect, &bytes[..len]);
    }

    /// `rect`の内側を、1つのパレット番号で塗りつぶします。
    ///
    /// イメージからはみ出した部分は無視します。
    ///
    /// # Errors
    ///
    /// パレットを持つ形式でなければ、[`ImageError::NotPalette`]を返します。
    #[doc(alias = "FillRectBaseImage")]
    pub fn fill_rect_pal_code(&mut self, rect: Rect, palette_no: u8) -> Result<(), ImageError> {
        self.palette().ok_or(ImageError::NotPalette)?;
        self.fill_bytes(rect, &[palette_no]);
        Ok(())
    }

    /// `rect`の内側の、全てのバイトを0にします。
    ///
    /// イメージからはみ出した部分は無視します。
    #[doc(alias = "ClearRectBaseImage")]
    #[doc(alias = "ClearRectSoftImage")]
    pub fn clear_rect(&mut self, rect: Rect) {
        self.fill_bytes(rect, &[0]);
    }

    /// `(x1, y1)`から`(x2, y2)`に線を引きます。
    ///
    /// DxLibと同じく、終点の`(x2, y2)`には描きません。始点と終点が同じなら、何も描きません。
    /// イメージからはみ出した部分は無視します。
    #[doc(alias = "DrawLineBaseImage")]
    #[doc(alias = "DrawLineSoftImage")]
    pub fn draw_line(&mut self, x1: i32, y1: i32, x2: i32, y2: i32, color: ColorU8) {
        let (bytes, len) = self.pixel_bytes(color);
        let (dx, dy) = (x1.abs_diff(x2), y1.abs_diff(y2));
        let steep = dy > dx;
        // 1画素ずつ進む軸と、遅れて進む軸。
        let ((major1, major2, long), (minor1, minor2, short), size) = if steep {
            ((y1, y2, dy), (x1, x2, dx), self.height)
        } else {
            ((x1, x2, dx), (y1, y2, dy), self.width)
        };
        // 進む軸の座標がイメージの中にある範囲だけを調べる。
        let (major1, size) = (i64::from(major1), i64::from(size));
        let (first, end) = if i64::from(major2) >= major1 {
            (-major1, size - major1)
        } else {
            (major1 - size + 1, major1 + 1)
        };
        let direction = |from: i64, to: i32| if i64::from(to) < from { -1 } else { 1 };
        let (step, minor1) = (direction(major1, major2), i64::from(minor1));
        let minor_step = direction(minor1, minor2);
        for count in first.max(0)..end.min(long.into()) {
            // countはlong未満なので、積は2の64乗に届かない。商はshort以下になる。
            let behind = (count as u64 * u64::from(short) / u64::from(long)) as i64;
            let (major, minor) = (major1 + count * step, minor1 + behind * minor_step);
            let (x, y) = if steep {
                (minor, major)
            } else {
                (major, minor)
            };
            self.put(x, y, &bytes[..len]);
        }
    }

    /// `(x, y)`を中心とする円を描きます。
    ///
    /// `fill`が`true`なら内側も塗り、`false`なら輪郭だけを描きます。
    /// 半径が0なら、中心の1画素だけを描きます。イメージからはみ出した部分は無視します。
    #[doc(alias = "DrawCircleBaseImage")]
    #[doc(alias = "DrawCircleSoftImage")]
    pub fn draw_circle(&mut self, x: i32, y: i32, radius: u32, color: ColorU8, fill: bool) {
        let (bytes, len) = self.pixel_bytes(color);
        let bytes = &bytes[..len];
        let circle = Circle(radius);
        let (x, y) = (i64::from(x), i64::from(y));
        // 半径が大きくても時間がかからないように、イメージの中にある行と列だけを調べる。
        for row in visible(y, radius, self.height) {
            let height = row.abs_diff(y);
            let wide = circle.wide(height);
            if height > wide {
                if fill {
                    let half = circle.narrow(height) as i64;
                    self.put_span(x - half, x + half, row, bytes);
                }
                continue;
            }
            let half = wide as i64;
            if fill {
                self.put_span(x - half, x + half, row, bytes);
            } else {
                self.put(x - half, row, bytes);
                self.put(x + half, row, bytes);
            }
        }
        if fill {
            return;
        }
        for column in visible(x, radius, self.width) {
            let height = column.abs_diff(x);
            let wide = circle.wide(height);
            if height <= wide {
                self.put(column, y - wide as i64, bytes);
                self.put(column, y + wide as i64, bytes);
            }
        }
    }

    /// 色を、この形式の1画素のバイト列にする。使うのは先頭の、返した長さの分だけ。
    fn pixel_bytes(&self, color: ColorU8) -> ([u8; 16], usize) {
        let mut bytes = [0; 16];
        let len = self.pixel_byte();
        self.format
            .write(&mut bytes[..len], Component::from_color(color), no_shave);
        (bytes, len)
    }

    /// `rect`のイメージに重なる部分に、`bytes`を繰り返し書く。
    fn fill_bytes(&mut self, rect: Rect, bytes: &[u8]) {
        let Some(rect) = self.rect().intersect(rect) else {
            return;
        };
        let pixel_byte = self.pixel_byte();
        // イメージの内側なので、座標は0以上である。
        let columns = rect.left as usize * pixel_byte..rect.right as usize * pixel_byte;
        for row in self
            .rows_mut()
            .take(rect.bottom as usize)
            .skip(rect.top as usize)
        {
            for pixel in row[columns.clone()].chunks_exact_mut(bytes.len()) {
                pixel.copy_from_slice(bytes);
            }
        }
    }

    /// イメージの中なら1画素を書く。
    fn put(&mut self, x: i64, y: i64, bytes: &[u8]) {
        self.put_span(x, x, y, bytes);
    }

    /// `y`行の、`left`から`right`までを書く。両端を含む。
    fn put_span(&mut self, left: i64, right: i64, y: i64, bytes: &[u8]) {
        let (left, right) = (left.max(0), right.min(i64::from(self.width) - 1));
        if !(0..i64::from(self.height)).contains(&y) || left > right {
            return;
        }
        // 範囲を確かめたので、どれも0以上で、イメージの内側にある。
        let start = self.offset(left as usize, y as usize);
        let end = self.offset(right as usize, y as usize) + bytes.len();
        for pixel in self.data.as_mut()[start..end].chunks_exact_mut(bytes.len()) {
            pixel.copy_from_slice(bytes);
        }
    }
}

/// 中心から`radius`以内の座標のうち、イメージの中にある範囲。
fn visible(center: i64, radius: u32, size: u32) -> Range<i64> {
    let radius = i64::from(radius);
    (center - radius).max(0)..(center + radius + 1).min(size.into())
}

/// 指定した半径の円周の位置。
///
/// 原典は、円周の8分の1を、軸の上の点`(radius, 0)`から1画素ずつたどる。中心に近い軸の距離がnのとき、
/// 離れた軸の距離は`k * (k - 1) < radius^2 - n^2`となる最大のkになる。これを直接求める。
struct Circle(u32);

impl Circle {
    /// 中心に近い軸の距離が`near`の点の、離れた軸の距離。
    ///
    /// `near`は半径以下とする。結果が`near`より小さければ、たどる8分の1の外にある。
    fn wide(&self, near: u64) -> u64 {
        let radius = u64::from(self.0);
        let Some(rest) = (radius * radius - near * near).checked_sub(1) else {
            return 0;
        };
        // rootは2の32乗未満なので、積はあふれない。
        let root = rest.isqrt();
        if root * (root + 1) <= rest {
            root + 1
        } else {
            root
        }
    }

    /// 離れた軸の距離が`far`になる点のうち、最も遠いものの、近い軸の距離。
    ///
    /// `far`は1以上、半径以下とする。
    fn narrow(&self, far: u64) -> u64 {
        let radius = u64::from(self.0);
        (radius * radius - far * (far - 1) - 1).isqrt()
    }
}
