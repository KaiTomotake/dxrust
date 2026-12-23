//! ウィンドウの様式と位置の計算。

use windows::Win32::{
    Foundation::RECT,
    UI::WindowsAndMessaging::{
        AdjustWindowRectEx,
        WINDOW_EX_STYLE,
        WINDOW_STYLE,
        WS_CAPTION,
        WS_MINIMIZEBOX,
        WS_POPUP,
        WS_SYSMENU,
    },
};

use crate::{
    Rect,
    error::{OsError, OsResultExt as _},
};

/// 原典の、既定のウィンドウモードと同じ様式。
pub(super) const WINDOW_MODE_STYLE: WINDOW_STYLE =
    WINDOW_STYLE(WS_POPUP.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0);
pub(super) const FULL_SCREEN_STYLE: WINDOW_STYLE = WS_POPUP;

/// クライアント領域を(0, 0)から始まる`width`×`height`にする、枠を含めた矩形を返す。
pub(super) fn frame(style: WINDOW_STYLE, width: u32, height: u32) -> Result<Rect, OsError> {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: width as i32,
        bottom: height as i32,
    };
    // SAFETY: `rect`は読み書き可能で、呼び出しの間だけ使われる。
    unsafe { AdjustWindowRectEx(&mut rect, style, false, WINDOW_EX_STYLE(0)) }
        .os("AdjustWindowRectEx")?;
    Ok(Rect::new(rect.left, rect.top, rect.right, rect.bottom))
}

/// `frame`と同じ大きさの矩形を、`area`の中央に置く。
pub(super) fn center(frame: Rect, area: Rect) -> Rect {
    let (width, height) = (frame.width() as i32, frame.height() as i32);
    let left = area.left + (area.width() as i32 - width) / 2;
    let top = area.top + (area.height() as i32 - height) / 2;
    Rect::new(left, top, left + width, top + height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 領域の中央に置く() {
        // 枠が左右に8、上に31、下に8ある640×480のウィンドウ。
        let frame = Rect::new(-8, -31, 648, 488);
        let area = Rect::new(-1920, 100, 0, 1180);
        // 左: -1920 + (1920 - 656) / 2、上: 100 + (1080 - 519) / 2
        assert_eq!(center(frame, area), Rect::new(-1288, 380, -632, 899));
    }

    #[test]
    fn 領域より大きければ均等にはみ出す() {
        let area = Rect::new(0, 0, 100, 100);
        assert_eq!(
            center(Rect::new(0, 0, 200, 140), area),
            Rect::new(-50, -20, 150, 120)
        );
    }
}
