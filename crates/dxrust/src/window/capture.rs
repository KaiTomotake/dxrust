//! デスクトップとほかのウィンドウの画像の取得。

use dxrust_core::{BaseImage, Error as CoreError, ImageDataMut, ImageError};
use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        GetSystemMetrics,
        SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN,
        SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    },
};

use super::{check_window, client_size_of};
use crate::{Dx, Error, Graph, GraphOptions, Rect, TransColor, WindowError, gdi::WindowDc};

/// すべてのディスプレイを囲む矩形。
fn virtual_screen() -> Rect {
    // SAFETY: 番号を渡して、値を得るだけである。
    let [x, y, width, height] = [
        SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
        SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN,
    ]
    .map(|index| unsafe { GetSystemMetrics(index) });
    Rect::new(x, y, x + width, y + height)
}

/// 取得する範囲と、写す先の位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Transfer {
    source: Rect,
    dest: (i32, i32),
}

/// `rect`のうち、`screen`の中にあり、大きさが`size`の写す先に収まる部分を求める。
///
/// `rect`の左上を、写す先の`(x, y)`に合わせる。`rect`が空か、残る部分がなければ`Error`にする。
fn clip(
    rect: Rect,
    screen: Rect,
    size: (u32, u32),
    (x, y): (i32, i32),
) -> Result<Transfer, CoreError> {
    // 極端な座標でもあふれないように、`i64`で計算する。
    let axis = |start: i32, end: i32, screen: (i32, i32), size: u32, dest: i32| {
        let shift = i64::from(dest) - i64::from(start);
        let first = i64::from(start.max(screen.0)).max(-shift);
        let last = i64::from(end.min(screen.1)).min(i64::from(size) - shift);
        // 残る部分は、画面と写す先の両方の中にあるため、`i32`に収まる。
        (first < last).then(|| (first as i32, last as i32, (first + shift) as i32))
    };
    let horizontal = axis(
        rect.left,
        rect.right,
        (screen.left, screen.right),
        size.0,
        x,
    );
    let vertical = axis(
        rect.top,
        rect.bottom,
        (screen.top, screen.bottom),
        size.1,
        y,
    );
    match (horizontal, vertical) {
        (Some((left, right, x)), Some((top, bottom, y))) if !rect.is_empty() => Ok(Transfer {
            source: Rect::new(left, top, right, bottom),
            dest: (x, y),
        }),
        _ => Err(ImageError::InvalidRect(rect).into()),
    }
}

/// 画面を取得する関数です。
///
/// 座標は、プライマリディスプレイの左上を(0, 0)とする画面座標です。左や上に別のディスプレイがあると、負の値にもなります。
///
/// 著作権保護などのために取得を禁止しているウィンドウは写りません。マウスカーソルも写りません。
impl Dx {
    /// デスクトップの`rect`の画素を、`dest`の`(dest_x, dest_y)`に写します。
    /// `GetDesktopScreenBaseImage`、`GetDesktopScreenSoftImage`、`GetDesktopScreenGraphMemImage`に当たります。
    ///
    /// ディスプレイの外の部分と、`dest`からはみ出す部分は写しません。`dest`のその部分は変わりません。
    /// アルファは最大値になります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{BaseImage, ColorData, Rect};
    ///
    /// let mut image = BaseImage::new(320, 240, ColorData::XRGB8)?;
    /// dx.get_desktop_screen_base_image(Rect::new(0, 0, 320, 240), &mut image, 0, 0)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - `rect`が空のときと、写せる部分がないとき: [`ImageError::InvalidRect`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 画面を取得できないとき: [`Error::Window`]か[`Error::Dib`]
    #[doc(alias = "GetDesktopScreenBaseImage")]
    #[doc(alias = "GetDesktopScreenSoftImage")]
    #[doc(alias = "GetDesktopScreenGraphMemImage")]
    pub fn get_desktop_screen_base_image<D: ImageDataMut>(
        &self,
        rect: Rect,
        dest: &mut BaseImage<D>,
        dest_x: i32,
        dest_y: i32,
    ) -> Result<(), Error> {
        self.enter();
        let size = (dest.width(), dest.height());
        let transfer = clip(rect, virtual_screen(), size, (dest_x, dest_y))?;
        let image = WindowDc::new(None)?.read(transfer.source)?;
        image.blt(dest, transfer.dest.0, transfer.dest.1);
        Ok(())
    }

    /// デスクトップの`rect`の画素を、`graph`の`(dest_x, dest_y)`に写します。`GetDesktopScreenGraph`に当たります。
    ///
    /// 写す部分は、[`Dx::get_desktop_screen_base_image`]と同じです。`graph`にミップマップがあれば、作り直します。
    ///
    /// # Errors
    ///
    /// - [`Dx::get_desktop_screen_base_image`]と同じエラー
    /// - `graph`に写せないとき: [`Dx::blt_to_graph`]と同じエラー
    #[doc(alias = "GetDesktopScreenGraph")]
    pub fn get_desktop_screen_graph(
        &self,
        rect: Rect,
        graph: &Graph,
        dest_x: i32,
        dest_y: i32,
    ) -> Result<(), Error> {
        self.capture_to_graph(None, rect, graph, (dest_x, dest_y))
    }

    /// `hwnd`のウィンドウの、クライアント領域の`rect`の画素を、`graph`の`(dest_x, dest_y)`に写します。
    /// `GetOtherWindowGraph`に当たります。
    ///
    /// 座標は、クライアント領域の左上を(0, 0)とします。クライアント領域の外の部分と、`graph`からはみ出す部分は写しません。
    ///
    /// Direct3Dなどで描くウィンドウでは、内容を取得できず、黒くなることがあります。
    /// その場合は、[`Dx::get_desktop_screen_graph`]で、表示されている部分を取得してください。
    ///
    /// # Errors
    ///
    /// - `hwnd`のウィンドウがないとき: [`WindowError::InvalidHandle`]
    /// - ほかは、[`Dx::get_desktop_screen_graph`]と同じです。最小化したウィンドウには写せる部分がないため、
    ///   [`ImageError::InvalidRect`]になります。
    #[doc(alias = "GetOtherWindowGraph")]
    pub fn get_other_window_graph(
        &self,
        hwnd: HWND,
        rect: Rect,
        graph: &Graph,
        dest_x: i32,
        dest_y: i32,
    ) -> Result<(), Error> {
        self.enter();
        check_window(hwnd)?;
        self.capture_to_graph(Some(hwnd), rect, graph, (dest_x, dest_y))
    }

    fn capture_to_graph(
        &self,
        hwnd: Option<HWND>,
        rect: Rect,
        graph: &Graph,
        dest: (i32, i32),
    ) -> Result<(), Error> {
        let size = self.graph_size(graph)?;
        let screen = match hwnd {
            Some(hwnd) => {
                let (width, height) = client_size_of(hwnd).map_err(WindowError::from)?;
                Rect::new(0, 0, width as i32, height as i32)
            }
            None => virtual_screen(),
        };
        let transfer = clip(rect, screen, size, dest)?;
        let image = WindowDc::new(hwnd)?.read(transfer.source)?;
        let options = GraphOptions {
            trans_color: TransColor::None,
            ..Default::default()
        };
        self.blt_to_graph(&image, transfer.dest.0, transfer.dest.1, graph, &options)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::new(-100, 0, 200, 150);

    fn transfer(source: Rect, dest: (i32, i32)) -> Result<Transfer, CoreError> {
        Ok(Transfer { source, dest })
    }

    #[test]
    fn 画面と写す先に収まる部分を求める() {
        let size = (50, 40);
        // どちらにも収まる。
        let rect = Rect::new(10, 20, 30, 40);
        assert_eq!(clip(rect, SCREEN, size, (5, 6)), transfer(rect, (5, 6)));
        // 画面の左上にはみ出した分だけ、写す先もずらす。
        assert_eq!(
            clip(Rect::new(-110, -3, -90, 17), SCREEN, size, (5, 6)),
            transfer(Rect::new(-100, 0, -90, 17), (15, 9))
        );
        // 画面の右下にはみ出す。
        assert_eq!(
            clip(Rect::new(190, 140, 210, 160), SCREEN, size, (5, 6)),
            transfer(Rect::new(190, 140, 200, 150), (5, 6))
        );
        // 写す先の左上にはみ出す。
        assert_eq!(
            clip(rect, SCREEN, size, (-4, -7)),
            transfer(Rect::new(14, 27, 30, 40), (0, 0))
        );
        // 写す先の右下にはみ出す。
        assert_eq!(
            clip(rect, SCREEN, size, (45, 38)),
            transfer(Rect::new(10, 20, 15, 22), (45, 38))
        );
    }

    #[test]
    fn 写せる部分がなければエラーにする() {
        let size = (50, 40);
        let inside = Rect::new(0, 0, 10, 10);
        for (rect, dest) in [
            (Rect::new(0, 0, 0, 10), (0, 0)),
            (Rect::new(0, 0, 10, 0), (0, 0)),
            (Rect::new(10, 0, 0, 10), (0, 0)),
            (Rect::new(200, 0, 210, 10), (0, 0)),
            (Rect::new(0, 150, 10, 160), (0, 0)),
            (Rect::new(-110, 0, -100, 10), (0, 0)),
            (inside, (50, 0)),
            (inside, (0, 40)),
            (inside, (-10, 0)),
            (inside, (0, -10)),
            (inside, (i32::MIN, i32::MAX)),
        ] {
            let error = CoreError::from(ImageError::InvalidRect(rect));
            assert_eq!(
                clip(rect, SCREEN, size, dest),
                Err(error),
                "{rect:?}, {dest:?}"
            );
        }
    }

    #[test]
    fn 極端な座標でもあふれない() {
        let rect = Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX);
        assert_eq!(
            clip(rect, SCREEN, (u32::MAX, u32::MAX), (i32::MIN, i32::MIN)),
            transfer(Rect::new(0, 0, 200, 150), (0, 0))
        );
        // 画面が、写す先の右に大きく外れる。
        assert_eq!(
            clip(rect, SCREEN, (1000, 1000), (0, 0)),
            Err(ImageError::InvalidRect(rect).into())
        );
        let rect = Rect::new(-100, 0, i32::MAX, i32::MAX);
        assert_eq!(
            clip(rect, SCREEN, (1000, 1000), (0, 0)),
            transfer(SCREEN, (0, 0))
        );
    }
}
