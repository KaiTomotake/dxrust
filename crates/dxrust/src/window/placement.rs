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

/// ウィンドウを、`work`の中央に置いたときの矩形を返す。
///
/// `frame`は、クライアント領域の左上を原点とする、枠を含めた矩形。`client`はクライアント領域の大きさ。
/// `monitor`はモニター全体、`work`はそこからタスクバーなどを除いた領域。
///
/// 原典と同じく、クライアント領域が`monitor`からはみ出すときは、収まる位置に動かす。収まらない大きさなら、
/// 左上を`monitor`の左上に合わせる。
pub(super) fn center(frame: Rect, client: (u32, u32), monitor: Rect, work: Rect) -> Rect {
    let left = center_axis(
        (frame.left, frame.right, client.0),
        (monitor.left, monitor.right),
        (work.left, work.right),
    );
    let top = center_axis(
        (frame.top, frame.bottom, client.1),
        (monitor.top, monitor.bottom),
        (work.top, work.bottom),
    );
    Rect::new(
        left + frame.left,
        top + frame.top,
        left + frame.right,
        top + frame.bottom,
    )
}

/// 1つの軸について、クライアント領域の始まりの座標を返す。`window`は枠の始まり、終わり、クライアント領域の幅。
fn center_axis(window: (i32, i32, u32), monitor: (i32, i32), work: (i32, i32)) -> i32 {
    let (frame_start, frame_end, client) = window;
    let margin = (work.1 - work.0) - (frame_end - frame_start);
    let start = work.0 + margin / 2 - frame_start;
    start.min(monitor.1 - client as i32).max(monitor.0)
}

/// 画面座標の`rect`を、`SetWindowPlacement`が使う作業領域座標に変換する。
///
/// `monitor`はモニター全体、`work`はそこからタスクバーなどを除いた領域。作業領域座標は、タスクバーが
/// 占める幅だけ原点がずれる。
pub(super) fn to_workspace(rect: Rect, monitor: Rect, work: Rect) -> Rect {
    let (x, y) = (work.left - monitor.left, work.top - monitor.top);
    Rect::new(rect.left - x, rect.top - y, rect.right - x, rect.bottom - y)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 枠が左右に8、上に31、下に8あるウィンドウを置き、左上を返す。
    fn place(client: (u32, u32), monitor: Rect, work: Rect) -> (i32, i32) {
        let (width, height) = (client.0 as i32, client.1 as i32);
        let frame = Rect::new(-8, -31, width + 8, height + 8);
        let rect = center(frame, client, monitor, work);
        assert_eq!(
            (rect.width(), rect.height()),
            (frame.width(), frame.height())
        );
        (rect.left, rect.top)
    }

    #[test]
    fn 作業領域の中央に置く() {
        let monitor = Rect::new(-1920, 100, 0, 1180);
        // 左: -1920 + (1920 - 656) / 2、上: 100 + (1080 - 519) / 2
        assert_eq!(place((640, 480), monitor, monitor), (-1288, 380));
        // 上に40、左に60のタスクバーがある場合は、その分の半分だけずれる。
        let work = Rect::new(-1860, 140, 0, 1180);
        assert_eq!(place((640, 480), monitor, work), (-1258, 400));
    }

    #[test]
    fn 画面に収まるように動かす() {
        let monitor = Rect::new(-1920, 100, 0, 1180);
        let work = Rect::new(-1920, 100, 0, 1140);
        for work in [monitor, work] {
            // モニターと同じ大きさなら、クライアント領域がモニターに重なる。
            assert_eq!(place((1920, 1080), monitor, work), (-1928, 69));
            // 大きすぎるときは、はみ出す軸だけ左上を合わせる。
            assert_eq!(place((3000, 100), monitor, work).0, -1928);
            assert_eq!(place((100, 2000), monitor, work).1, 69);
        }
        assert_eq!(place((3000, 480), monitor, monitor).1, 380);
        // 高さ1079: 中央では上が100 + (1080 - 1118) / 2 = 81、クライアント領域が112から1191になり、
        // 下に11はみ出す。
        assert_eq!(place((640, 1079), monitor, monitor).1, 70);
    }

    #[test]
    fn 作業領域座標に変換する() {
        let monitor = Rect::new(0, 0, 1920, 1080);
        let rect = Rect::new(100, 200, 500, 600);
        for (work, expected) in [
            // タスクバーが下、右、上、左にある場合。
            (Rect::new(0, 0, 1920, 1040), rect),
            (Rect::new(0, 0, 1860, 1080), rect),
            (Rect::new(0, 40, 1920, 1080), Rect::new(100, 160, 500, 560)),
            (Rect::new(60, 0, 1920, 1080), Rect::new(40, 200, 440, 600)),
        ] {
            assert_eq!(to_workspace(rect, monitor, work), expected);
        }
        // 左上に別のモニターがあり、左と上に幅がある場合。
        assert_eq!(
            to_workspace(
                Rect::new(-1800, -900, -1000, -300),
                Rect::new(-1920, -1080, 0, 0),
                Rect::new(-1860, -1040, 0, 0),
            ),
            Rect::new(-1860, -940, -1060, -340)
        );
    }
}
