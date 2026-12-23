//! 描画画面を、ウィンドウのどこに表示するかの計算。

use crate::Rect;

/// 決まった大きさで、左上に合わせる。ウィンドウモードで使う。
pub(super) fn top_left((width, height): (u32, u32)) -> Rect {
    Rect::new(0, 0, width as i32, height as i32)
}

/// 縦横比を保って、`target`に収まる最大の大きさで中央に置く。フルスクリーンと、最大化したウィンドウなどで使う。
///
/// 端数は原典と同じく切り捨てる。大きさが0にならないようにする。
pub(super) fn fit(screen: (u32, u32), target: (u32, u32)) -> Rect {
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
}
