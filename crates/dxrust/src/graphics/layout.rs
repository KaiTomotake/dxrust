//! 描画画面を、ウィンドウのどこに表示するかの計算。

use crate::Rect;

/// 大きさが`target`の表示先で、描画画面を表示する矩形を返す。
///
/// `image`があれば、その大きさにして左上に合わせる。なければ、縦横比を保って収まる大きさにし、中央に置く。
pub(super) fn image_rect(
    screen: (u32, u32),
    target: (u32, u32),
    image: Option<(u32, u32)>,
) -> Rect {
    match image {
        Some(image) => top_left(image),
        None => fit(screen, target),
    }
}

/// 大きさが`screen`の描画画面のうち、表示する範囲を返す。`display_area`が画面と重ならなければ`None`を返す。
pub(crate) fn visible_area(screen: (u32, u32), display_area: Option<Rect>) -> Option<Rect> {
    let screen = Rect::new(0, 0, screen.0 as i32, screen.1 as i32);
    match display_area {
        Some(area) => area.intersect(screen),
        None => Some(screen),
    }
}

/// 描画画面を表示している場所。描画画面の座標と、ディスプレイの座標を変換する。
#[derive(Debug, Clone, Copy)]
pub(crate) struct ImageView {
    /// 描画画面のうち、表示している範囲。空にはならない。
    area: Rect,
    /// クライアント領域の左上の、画面座標。
    origin: (i32, i32),
    /// クライアント領域の中で、描画画面を表示している矩形。大きさは0にならない。
    image: Rect,
}

impl ImageView {
    /// `area`は、大きさが`screen`の描画画面のうち、表示する範囲。`client`は、空でないクライアント領域の
    /// 画面座標。`image`は`image_rect`と同じ。
    pub(crate) fn new(
        area: Rect,
        screen: (u32, u32),
        client: Rect,
        image: Option<(u32, u32)>,
    ) -> Self {
        Self {
            area,
            origin: (client.left, client.top),
            image: image_rect(screen, (client.width(), client.height()), image),
        }
    }

    /// 画面座標を、描画画面の座標に変換する。
    pub(crate) fn desktop_to_screen(&self, (x, y): (i32, i32)) -> (i32, i32) {
        self.client_to_screen((
            x.saturating_sub(self.origin.0),
            y.saturating_sub(self.origin.1),
        ))
    }

    /// クライアント領域の座標を、描画画面の座標に変換する。
    ///
    /// 端数は負の方向に切り捨てる。0の方向に切り捨てると、すぐ外側の位置が、内側の0になるためである。
    pub(crate) fn client_to_screen(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let convert = |value: i32, start: i32, size: u32, first: i32, length: u32| {
            let offset = i64::from(value) - i64::from(start);
            let result = (offset * i64::from(length)).div_euclid(i64::from(size));
            (i64::from(first) + result).clamp(i32::MIN.into(), i32::MAX.into()) as i32
        };
        let (area, image) = (self.area, self.image);
        (
            convert(x, image.left, image.width(), area.left, area.width()),
            convert(y, image.top, image.height(), area.top, area.height()),
        )
    }

    /// 描画画面の座標を、画面座標に変換する。表示していない座標は、表示している範囲の最も近い端に移す。
    ///
    /// その座標に対応する範囲の、左上の位置を返す。拡大しているときは、逆に変換すると元の座標に戻る。
    pub(crate) fn screen_to_desktop(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let convert = |value: i32, first: i32, length: u32, start: i32, size: u32| {
            let (size, length) = (i64::from(size), i64::from(length));
            let value = (i64::from(value) - i64::from(first)).clamp(0, length - 1);
            // 端数を切り上げる。縮小しているときに、右下の端が外側にならないようにする。
            let offset = ((value * size + length - 1) / length).min(size - 1);
            start.saturating_add(offset as i32)
        };
        let (area, image) = (self.area, self.image);
        (
            convert(
                x,
                area.left,
                area.width(),
                self.origin.0.saturating_add(image.left),
                image.width(),
            ),
            convert(
                y,
                area.top,
                area.height(),
                self.origin.1.saturating_add(image.top),
                image.height(),
            ),
        )
    }
}

/// 決まった大きさで、左上に合わせる。ウィンドウモードで使う。
fn top_left((width, height): (u32, u32)) -> Rect {
    Rect::new(0, 0, width as i32, height as i32)
}

/// 縦横比を保って、`target`に収まる最大の大きさで中央に置く。フルスクリーンと、最大化したウィンドウなどで使う。
///
/// 端数は原典と同じく切り捨てる。大きさが0にならないようにする。
fn fit(screen: (u32, u32), target: (u32, u32)) -> Rect {
    let (screen_width, screen_height) = (u64::from(screen.0), u64::from(screen.1));
    let (target_width, target_height) = (u64::from(target.0), u64::from(target.1));
    let scaled_width = target_height * screen_width / screen_height;
    let (width, height) = if scaled_width < target_width {
        (scaled_width.max(1), target_height)
    } else {
        (
            target_width,
            (target_width * screen_height / screen_width).max(1),
        )
    };
    let left = (target_width - width) / 2;
    let top = (target_height - height) / 2;
    Rect::new(
        left as i32,
        top as i32,
        (left + width) as i32,
        (top + height) as i32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 画面の全体を表示する場合。
    fn full_view(screen: (u32, u32), client: Rect, image: Option<(u32, u32)>) -> ImageView {
        ImageView::new(top_left(screen), screen, client, image)
    }

    #[test]
    fn 決まった大きさで左上に合わせる() {
        assert_eq!(top_left((640, 480)), Rect::new(0, 0, 640, 480));
    }

    // 期待値は、原典の`Graphics_Screen_SetupFullScreenScalingDestRect`の式を手で計算した値。
    #[test]
    fn 横長の画面では左右に余白ができる() {
        assert_eq!(fit((640, 480), (1920, 1080)), Rect::new(240, 0, 1680, 1080));
    }

    #[test]
    fn 縦長の画面では上下に余白ができる() {
        assert_eq!(fit((640, 480), (1080, 1920)), Rect::new(0, 555, 1080, 1365));
    }

    #[test]
    fn 縦横比が同じなら全体に広がる() {
        assert_eq!(fit((640, 360), (1920, 1080)), Rect::new(0, 0, 1920, 1080));
        assert_eq!(fit((1920, 1080), (640, 360)), Rect::new(0, 0, 640, 360));
    }

    #[test]
    fn 端数は切り捨てる() {
        // 幅は 100 * 3 / 7 = 42、余白は (100 - 42) / 2 = 29
        assert_eq!(fit((3, 7), (100, 100)), Rect::new(29, 0, 71, 100));
        // 高さは 100 * 3 / 7 = 42
        assert_eq!(fit((7, 3), (100, 100)), Rect::new(0, 29, 100, 71));
    }

    #[test]
    fn 極端な縦横比でも大きさが0にならない() {
        assert_eq!(fit((1, 16384), (100, 100)), Rect::new(49, 0, 50, 100));
        assert_eq!(fit((16384, 1), (100, 100)), Rect::new(0, 49, 100, 50));
    }

    // 期待値は、原典の`ConvScreenPositionToDxScreenPosition`などの式で計算した値。
    #[test]
    fn 拡大した画面の座標を変換する() {
        // 320×240を2.5倍にし、クライアント領域を(100, 50)に置く。
        let client = Rect::new(100, 50, 900, 650);
        let view = full_view((320, 240), client, Some((800, 600)));
        for (desktop, screen) in [
            ((100, 50), (0, 0)),
            ((102, 52), (0, 0)),
            ((103, 53), (1, 1)),
            ((899, 649), (319, 239)),
            ((900, 650), (320, 240)),
        ] {
            assert_eq!(view.desktop_to_screen(desktop), screen, "{desktop:?}");
        }
        assert_eq!(view.client_to_screen((799, 0)), (319, 0));
    }

    #[test]
    fn 余白のある画面の座標を変換する() {
        // 640×480は、(240, 0)から1440×1080の大きさで表示する。原点は左のディスプレイにある。
        let view = full_view((640, 480), Rect::new(-1920, 0, 0, 1080), None);
        for (desktop, screen) in [
            ((-1680, 0), (0, 0)),
            ((-1678, 2), (0, 0)),
            ((-1677, 3), (1, 1)),
            ((-960, 540), (320, 240)),
            ((-241, 1079), (639, 479)),
            ((-240, 1080), (640, 480)),
        ] {
            assert_eq!(view.desktop_to_screen(desktop), screen, "{desktop:?}");
        }
        assert_eq!(view.screen_to_desktop((0, 0)), (-1680, 0));
        // 1 * 1440 / 640 = 2.25 を切り上げる。
        assert_eq!(view.screen_to_desktop((1, 1)), (-1677, 3));
    }

    #[test]
    fn 画面のすぐ外側は負の座標になる() {
        let client = Rect::new(10, 20, 650, 500);
        let view = full_view((320, 240), client, Some((640, 480)));
        assert_eq!(view.desktop_to_screen((9, 19)), (-1, -1));
        assert_eq!(view.desktop_to_screen((8, 18)), (-1, -1));
        assert_eq!(view.desktop_to_screen((7, 17)), (-2, -2));
    }

    #[test]
    fn 拡大していれば変換して元の座標に戻る() {
        for (width, height) in [(7, 5), (8, 6), (10, 13), (23, 100)] {
            let client = Rect::new(-3, 4, width - 3, height + 4);
            let view = full_view((7, 5), client, Some((width as u32, height as u32)));
            for x in 0..7 {
                for y in 0..5 {
                    let desktop = view.screen_to_desktop((x, y));
                    assert_eq!(view.desktop_to_screen(desktop), (x, y), "{width}×{height}");
                    // その座標になる、最も左上の位置である。
                    let (left, top) = view.desktop_to_screen((desktop.0 - 1, desktop.1 - 1));
                    assert_eq!((left, top), (x - 1, y - 1));
                }
            }
        }
    }

    #[test]
    fn 画面の外の座標は端に移す() {
        let client = Rect::new(100, 200, 740, 680);
        let view = full_view((320, 240), client, Some((640, 480)));
        assert_eq!(view.screen_to_desktop((-1, i32::MIN)), (100, 200));
        assert_eq!(view.screen_to_desktop((320, i32::MAX)), (738, 678));
        // 縮小しているときも、表示している範囲の中に収める。
        let view = full_view((640, 480), Rect::new(0, 0, 100, 75), Some((100, 75)));
        assert_eq!(view.screen_to_desktop((639, 479)), (99, 74));
    }

    #[test]
    fn 極端な座標でもあふれない() {
        let client = Rect::new(i32::MIN, i32::MAX - 1, i32::MIN + 1, i32::MAX);
        let view = full_view((16384, 16384), client, None);
        assert_eq!(
            view.desktop_to_screen((i32::MAX, i32::MIN)),
            (i32::MAX, i32::MIN)
        );
        assert_eq!(view.screen_to_desktop((5, 5)), (i32::MIN, i32::MAX - 1));
    }

    #[test]
    fn 画面の一部だけを表示しているときの座標を変換する() {
        // 320×240の画面のうち(40, 60)から160×120の範囲を、640×480に4倍で表示する。
        let view = ImageView::new(
            Rect::new(40, 60, 200, 180),
            (320, 240),
            Rect::new(100, 50, 740, 530),
            Some((640, 480)),
        );
        for (desktop, screen) in [
            ((100, 50), (40, 60)),
            ((103, 53), (40, 60)),
            ((104, 54), (41, 61)),
            ((739, 529), (199, 179)),
            ((740, 530), (200, 180)),
            ((99, 49), (39, 59)),
        ] {
            assert_eq!(view.desktop_to_screen(desktop), screen, "{desktop:?}");
        }
        assert_eq!(view.screen_to_desktop((41, 62)), (104, 58));
        // 表示していない座標は、表示している範囲の端に移す。
        assert_eq!(view.screen_to_desktop((0, 0)), (100, 50));
        assert_eq!(view.screen_to_desktop((319, 239)), (736, 526));
    }
}
