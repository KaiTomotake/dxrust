/// 整数座標の矩形です。
///
/// DxLibやWin32の`RECT`と同じく、左と上の辺を含み、右と下の辺を含みません。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rect {
    /// 左端のX座標。
    pub left: i32,
    /// 上端のY座標。
    pub top: i32,
    /// 右端のX座標。この座標は矩形に含まれません。
    pub right: i32,
    /// 下端のY座標。この座標は矩形に含まれません。
    pub bottom: i32,
}

impl Rect {
    /// 4辺の座標から矩形を作ります。
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// 幅を返します。左右が逆転しているときは0です。
    pub const fn width(self) -> u32 {
        if self.right > self.left {
            self.right.abs_diff(self.left)
        } else {
            0
        }
    }

    /// 高さを返します。上下が逆転しているときは0です。
    pub const fn height(self) -> u32 {
        if self.bottom > self.top {
            self.bottom.abs_diff(self.top)
        } else {
            0
        }
    }

    /// 含まれる点がないかを返します。
    pub const fn is_empty(self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    /// 左右か上下が逆転していれば、入れ替えた矩形を返します。
    ///
    /// ```
    /// use dxrust_core::Rect;
    ///
    /// assert_eq!(Rect::new(30, 5, 10, 8).adjust(), Rect::new(10, 5, 30, 8));
    /// ```
    pub fn adjust(self) -> Self {
        Self {
            left: self.left.min(self.right),
            top: self.top.min(self.bottom),
            right: self.left.max(self.right),
            bottom: self.top.max(self.bottom),
        }
    }

    /// `other`を完全に含むかを返します。どちらかが空なら`false`です。
    pub const fn contains_rect(self, other: Self) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.left <= other.left
            && self.top <= other.top
            && self.right >= other.right
            && self.bottom >= other.bottom
    }

    /// 点(x, y)が中にあるかを返します。左上の辺は含み、右下の辺は含みません。
    ///
    /// ```
    /// # use dxrust_core::Rect;
    /// let rect = Rect::new(10, 20, 30, 40);
    /// assert!(rect.contains_point((10, 20)));
    /// assert!(!rect.contains_point((30, 39)));
    /// ```
    pub const fn contains_point(self, (x, y): (i32, i32)) -> bool {
        self.left <= x && x < self.right && self.top <= y && y < self.bottom
    }

    /// 重なる部分を返します。重ならないときは`None`です。
    pub fn intersect(self, other: Self) -> Option<Self> {
        let overlap = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (!overlap.is_empty()).then_some(overlap)
    }
}

/// 小数座標の矩形です。画像の一部を指定するときに使います。
///
/// [`Rect`]からも変換できます。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RectF {
    /// 左端のX座標。
    pub left: f32,
    /// 上端のY座標。
    pub top: f32,
    /// 右端のX座標。
    pub right: f32,
    /// 下端のY座標。
    pub bottom: f32,
}

impl RectF {
    /// 4辺の座標から矩形を作ります。
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }
}

impl From<Rect> for RectF {
    fn from(rect: Rect) -> Self {
        Self::new(
            rect.left as f32,
            rect.top as f32,
            rect.right as f32,
            rect.bottom as f32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 幅と高さは右下の辺を含まない() {
        let rect = Rect::new(-10, 5, 20, 6);
        assert_eq!((rect.width(), rect.height()), (30, 1));
        assert!(!rect.is_empty());
    }

    #[test]
    fn 全範囲の矩形でも幅があふれない() {
        let rect = Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX);
        assert_eq!((rect.width(), rect.height()), (u32::MAX, u32::MAX));
    }

    #[test]
    fn 逆転した矩形と幅0の矩形は空になる() {
        for rect in [
            Rect::new(1, 0, 1, 5),
            Rect::new(0, 3, 5, 3),
            Rect::new(5, 0, 1, 5),
            Rect::new(0, 5, 5, 1),
        ] {
            assert!(rect.is_empty(), "{rect:?}");
        }
        assert_eq!(Rect::new(5, 6, 1, 2).width(), 0);
        assert_eq!(Rect::new(5, 6, 1, 2).height(), 0);
    }

    #[test]
    fn 逆転した辺だけを入れ替える() {
        let expected = Rect::new(-10, 5, 20, 8);
        for rect in [
            expected,
            Rect::new(20, 5, -10, 8),
            Rect::new(-10, 8, 20, 5),
            Rect::new(20, 8, -10, 5),
        ] {
            assert_eq!(rect.adjust(), expected, "{rect:?}");
        }
        let empty = Rect::new(3, 4, 3, 4);
        assert_eq!(empty.adjust(), empty);
        assert_eq!(
            Rect::new(i32::MAX, i32::MIN, i32::MIN, i32::MAX).adjust(),
            Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX)
        );
    }

    #[test]
    fn 辺を共有する矩形も内側に含む() {
        let outer = Rect::new(0, 0, 10, 10);
        assert!(outer.contains_rect(outer));
        assert!(outer.contains_rect(Rect::new(0, 0, 1, 1)));
        assert!(!outer.contains_rect(Rect::new(-1, 0, 5, 5)));
        assert!(!outer.contains_rect(Rect::new(0, -1, 5, 5)));
        assert!(!outer.contains_rect(Rect::new(0, 0, 11, 5)));
        assert!(!outer.contains_rect(Rect::new(0, 0, 5, 11)));
        assert!(!outer.contains_rect(Rect::new(3, 3, 3, 5)));
    }

    #[test]
    fn 点は左上の辺を含み右下の辺を含まない() {
        let rect = Rect::new(-5, 10, 5, 30);
        for point in [(-5, 10), (4, 29), (-5, 29), (4, 10), (0, 20)] {
            assert!(rect.contains_point(point), "{point:?}");
        }
        for point in [(-6, 20), (5, 20), (0, 9), (0, 30)] {
            assert!(!rect.contains_point(point), "{point:?}");
        }
        assert!(!Rect::new(3, 0, 3, 5).contains_point((3, 0)));
        assert!(!Rect::new(5, 0, 1, 5).contains_point((3, 1)));
    }

    #[test]
    fn 整数の矩形を小数の矩形にする() {
        assert_eq!(
            RectF::from(Rect::new(-1, 2, 3, 40)),
            RectF::new(-1.0, 2.0, 3.0, 40.0)
        );
    }

    #[test]
    fn 重なりは狭いほうの辺で決まる() {
        let a = Rect::new(0, 0, 10, 20);
        let b = Rect::new(5, -5, 30, 8);
        assert_eq!(a.intersect(b), Some(Rect::new(5, 0, 10, 8)));
        assert_eq!(b.intersect(a), Some(Rect::new(5, 0, 10, 8)));
    }

    #[test]
    fn 辺が接するだけなら重ならない() {
        let a = Rect::new(0, 0, 10, 10);
        assert_eq!(a.intersect(Rect::new(10, 0, 20, 10)), None);
        assert_eq!(a.intersect(Rect::new(0, 10, 10, 20)), None);
        assert_eq!(a.intersect(Rect::new(20, 20, 30, 30)), None);
        assert_eq!(a.intersect(Rect::new(8, 2, 3, 6)), None);
    }
}
