//! 大きさの変更と、枠の計算に関わるメッセージの処理。

use windows::Win32::{
    Foundation::{LRESULT, RECT},
    Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromRect, MonitorFromWindow},
    UI::WindowsAndMessaging::{SIZE_RESTORED, WM_EXITSIZEMOVE, WM_NCCALCSIZE, WM_SIZE, WM_SIZING},
};

use super::{message::Message, monitor_areas, to_rect};
use crate::{Rect, WindowError, app::Inner};

/// 枠をつかんで大きさを変える操作と、OSによる大きさの変更を扱う。
pub(super) fn handle_sizing(inner: &Inner, message: &Message) -> Option<LRESULT> {
    let window = &inner.window;
    if !window.window_mode() {
        return None;
    }
    match message.id {
        WM_SIZING => {
            // SAFETY: `WM_SIZING`の`lparam`は、処理が終わるまで有効な、読み書きできる`RECT`を指す。
            let rect = unsafe { (message.lparam.0 as *mut RECT).as_mut() }?;
            let edge = message.wparam.0 as u32;
            *rect = to_win32(drag(inner, message, edge, to_rect(*rect)).ok()?);
            Some(LRESULT(1))
        }
        WM_SIZE if message.wparam.0 == SIZE_RESTORED as usize && window.placing.get() == 0 => {
            if let Ok(size) = window.client_size()
                && size.0 != 0
                && size.1 != 0
            {
                window.update_layout(|layout| layout.client_size = size);
            }
            None
        }
        WM_EXITSIZEMOVE => {
            // 取り消した場合と、最後にディスプレイの端へ吸着させた場合は、大きさが異なるため比率を変えない。
            if let Some((size, rate)) = window.dragged.take()
                && window.client_size() == Ok(size)
            {
                window.update_layout(|layout| layout.extend_rate = (rate, rate));
            }
            None
        }
        _ => None,
    }
}

/// 枠をつかんで`rect`に変えようとしているときの、変えてよい矩形を返す。
fn drag(inner: &Inner, message: &Message, edge: u32, rect: Rect) -> Result<Rect, WindowError> {
    let window = &inner.window;
    let (outer, client) = (window.window_rect()?, window.client_size()?);
    let frame = (
        outer.width().saturating_sub(client.0),
        outer.height().saturating_sub(client.1),
    );
    // SAFETY: ウィンドウの位置を調べるだけで、必ずいずれかのモニターが返る。
    let monitor = unsafe { MonitorFromWindow(message.hwnd, MONITOR_DEFAULTTONEAREST) };
    let (area, _) = monitor_areas(monitor)?;
    let drag = window
        .layout
        .get()
        .drag(edge, rect, frame, (area.width(), area.height()));
    window
        .dragged
        .set(drag.rate.map(|rate| (drag.client, rate)));
    Ok(drag.rect)
}

/// 境界なし表示のウィンドウで、枠の幅を0にする。
pub(super) fn handle_frame(inner: &Inner, message: &Message) -> Option<LRESULT> {
    let layout = inner.window.layout.get();
    if message.id != WM_NCCALCSIZE || !layout.window_mode || !layout.borderless {
        return None;
    }
    // 何も変えずに0を返すと、ウィンドウ全体がクライアント領域になる。
    if inner.window.is_zoomed() {
        // 最大化すると、枠の幅だけディスプレイの外へ広がるため、見える範囲に収める。
        // SAFETY: `WM_NCCALCSIZE`の`lparam`は、`wparam`によらず、処理が終わるまで有効な、
        // 読み書きできる`RECT`から始まるデータを指す。
        let rect = unsafe { (message.lparam.0 as *mut RECT).as_mut() }?;
        // SAFETY: `rect`は有効で、必ずいずれかのモニターが返る。
        let monitor = unsafe { MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST) };
        if let Ok((_, work)) = monitor_areas(monitor)
            && let Some(visible) = to_rect(*rect).intersect(work)
        {
            *rect = to_win32(visible);
        }
    }
    Some(LRESULT(0))
}

fn to_win32(rect: Rect) -> RECT {
    RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}
