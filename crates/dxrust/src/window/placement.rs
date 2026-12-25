//! ウィンドウの設定から、様式、大きさ、位置を求める計算。

use dxrust_core::ColorU8;
use windows::Win32::{
    Foundation::RECT,
    UI::WindowsAndMessaging::{
        AdjustWindowRectEx,
        WINDOW_EX_STYLE,
        WINDOW_STYLE,
        WMSZ_BOTTOM,
        WMSZ_BOTTOMLEFT,
        WMSZ_BOTTOMRIGHT,
        WMSZ_LEFT,
        WMSZ_RIGHT,
        WMSZ_TOP,
        WMSZ_TOPLEFT,
        WMSZ_TOPRIGHT,
        WS_CAPTION,
        WS_EX_LAYERED,
        WS_EX_TOOLWINDOW,
        WS_EX_TRANSPARENT,
        WS_MAXIMIZEBOX,
        WS_MINIMIZEBOX,
        WS_POPUP,
        WS_SYSMENU,
        WS_THICKFRAME,
    },
};

use super::{MAX_SCREEN_SIZE, WindowStyleMode};
use crate::{
    Rect,
    error::{OsError, OsResultExt as _},
    graphics::visible_area,
};

/// 枠をつかんで変えられる最小の大きさ。原典と同じ。
const MIN_DRAG_SIZE: u32 = 16;

/// 大きさ、位置、様式を決める設定。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Layout {
    /// `false`ならフルスクリーン。
    pub(super) window_mode: bool,
    /// 描画画面の大きさ。
    pub(super) screen_size: (u32, u32),
    /// 320×240の描画画面を、640×480として表示するか。
    pub(super) emulation_320x240: bool,
    /// 描画画面のうち、表示する範囲。`None`なら全体。
    pub(super) display_area: Option<Rect>,
    pub(super) style: WindowStyleMode,
    /// 枠をつかんで大きさを変えられるか。
    pub(super) resizable: bool,
    /// クライアント領域の大きさに合わせて、画面を拡大するか。
    pub(super) fit_screen: bool,
    /// `base_size`に対する、表示する画像の比率。
    pub(super) extend_rate: (f64, f64),
    /// `fit_screen`が`false`のときの、クライアント領域の大きさ。
    pub(super) client_size: (u32, u32),
    /// 枠を隠すか。
    pub(super) borderless: bool,
    pub(super) min_size: Option<(u32, u32)>,
    pub(super) max_size: Option<(u32, u32)>,
    /// 様式によらず、最大化ボタンを付けるか。
    pub(super) maximize_box: bool,
    /// 裏画面のうち、透明にして表示する色。
    pub(super) trans_color: Option<ColorU8>,
    /// 画像でウィンドウの内容を決める関数を使うか。
    pub(super) use_layered: bool,
    /// 透明な部分を持つウィンドウで、マウスの操作を後ろのウィンドウに渡すか。
    pub(super) mouse_transparent: bool,
    /// 項目があり、表示する設定のメニューがあるか。
    pub(super) menu: bool,
    /// フルスクリーンでも、今、メニューを表示するか。
    pub(super) menu_in_full_screen: bool,
    /// ツールバーの高さ。なければ0。
    pub(super) tool_bar_height: u32,
}

impl Layout {
    /// 比率が1のときの、表示する画像の大きさを返す。
    pub(super) fn base_size(&self) -> (u32, u32) {
        let (width, height) = self.screen_size;
        if self.emulation_320x240 {
            (width * 2, height * 2)
        } else {
            (width, height)
        }
    }

    /// 描画画面のうち、表示する範囲を返す。設定した範囲が画面と重ならなければ`None`を返す。
    pub(super) fn visible_area(&self) -> Option<Rect> {
        visible_area(self.screen_size, self.display_area)
    }

    /// クライアント領域を`size`にする。画面を合わせるときは、比率を変える。
    pub(super) fn resize(&mut self, size: (u32, u32)) {
        self.client_size = size;
        if self.fit_screen {
            self.extend_rate = (
                f64::from(size.0) / f64::from(self.base_size().0),
                f64::from(size.1) / f64::from(self.base_size().1),
            );
        }
    }

    /// 配置し直しても、最大化した状態を保つか。
    pub(super) fn keeps_maximized(&self) -> bool {
        self.window_mode && self.style == WindowStyleMode::StartMaximized
    }

    /// 比率を掛けた、表示する画像の大きさを返す。
    pub(super) fn image_size(&self) -> (u32, u32) {
        let (width, height) = self.base_size();
        (
            scale(width, self.extend_rate.0),
            scale(height, self.extend_rate.1),
        )
    }

    /// ウィンドウモードで目標にする、クライアント領域の大きさを返す。
    pub(super) fn target_client(&self) -> (u32, u32) {
        let image = self.image_size();
        if self.fit_screen {
            return image;
        }
        let min = self.min_size.unwrap_or((1, 1));
        let max = self.max_size.unwrap_or((u32::MAX, u32::MAX));
        (
            self.client_size.0.min(image.0).max(min.0).min(max.0),
            self.client_size.1.min(image.1).max(min.1).min(max.1),
        )
    }

    /// 透明な部分を持つウィンドウにするか。
    pub(super) fn is_layered(&self) -> bool {
        self.window_mode && (self.trans_color.is_some() || self.use_layered)
    }

    /// メニューを、ウィンドウに付けるか。
    pub(super) fn shows_menu(&self) -> bool {
        // 枠を隠すか、画像で内容を決めるウィンドウでは、メニューは見えない。
        self.menu
            && if self.window_mode {
                !self.borderless && !self.is_layered()
            } else {
                self.menu_in_full_screen
            }
    }

    /// クライアント領域のうち、ツールバーが使う高さを返す。表示していなければ0を返す。
    pub(super) fn shown_tool_bar_height(&self) -> u32 {
        if self.window_mode && !self.is_layered() {
            self.tool_bar_height
        } else {
            0
        }
    }

    pub(super) fn window_style(&self) -> WINDOW_STYLE {
        if !self.window_mode {
            return WS_POPUP;
        }
        let style = match self.style {
            WindowStyleMode::Default | WindowStyleMode::ToolWindow => {
                WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX
            }
            WindowStyleMode::NoTitleBar | WindowStyleMode::ToolWindowNoTitleBar => WS_SYSMENU,
            WindowStyleMode::NoMinimizeButton => WS_CAPTION | WS_SYSMENU,
            WindowStyleMode::MaximizeButton | WindowStyleMode::StartMaximized => {
                WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX
            }
            WindowStyleMode::TitleBarOnly => WS_CAPTION,
        };
        let frame = if self.resizable {
            WS_THICKFRAME
        } else {
            WINDOW_STYLE(0)
        };
        let maximize_box = if self.maximize_box {
            WS_MAXIMIZEBOX
        } else {
            WINDOW_STYLE(0)
        };
        WS_POPUP | style | frame | maximize_box
    }

    pub(super) fn window_ex_style(&self) -> WINDOW_EX_STYLE {
        let mut style = match self.style {
            WindowStyleMode::ToolWindow | WindowStyleMode::ToolWindowNoTitleBar
                if self.window_mode =>
            {
                WS_EX_TOOLWINDOW
            }
            _ => WINDOW_EX_STYLE(0),
        };
        if self.is_layered() {
            style |= WS_EX_LAYERED;
            if self.mouse_transparent {
                style |= WS_EX_TRANSPARENT;
            }
        }
        style
    }

    /// クライアント領域を(0, 0)から始まる`client`の大きさにする、枠と1行のメニューを含めた矩形を返す。
    pub(super) fn frame(&self, client: (u32, u32)) -> Result<Rect, OsError> {
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: client.0 as i32,
            bottom: client.1 as i32,
        };
        if !(self.window_mode && self.borderless) {
            let (style, ex_style) = (self.window_style(), self.window_ex_style());
            // SAFETY: `rect`は読み書き可能で、呼び出しの間だけ使われる。
            unsafe { AdjustWindowRectEx(&mut rect, style, self.shows_menu(), ex_style) }
                .os("AdjustWindowRectEx")?;
        }
        Ok(Rect::new(rect.left, rect.top, rect.right, rect.bottom))
    }

    /// 枠をつかんで`rect`に変えようとしているウィンドウの、変えてよい矩形を求める。
    ///
    /// `edge`は`WMSZ_…`の値、`frame`は枠の幅と高さの合計、`desktop`はモニターの大きさ。
    pub(super) fn drag(
        &self,
        edge: u32,
        rect: Rect,
        frame: (u32, u32),
        desktop: (u32, u32),
    ) -> Drag {
        let wanted = (
            rect.width().saturating_sub(frame.0),
            rect.height().saturating_sub(frame.1),
        );
        let (client, rate) = if self.fit_screen {
            let limit = (
                desktop.0.saturating_sub(frame.0).max(1),
                desktop.1.saturating_sub(frame.1).max(1),
            );
            let rate = self.drag_rate(edge, wanted, limit);
            let (width, height) = self.base_size();
            ((scale(width, rate), scale(height, rate)), Some(rate))
        } else {
            let resized = Self {
                client_size: wanted,
                min_size: self.min_size.or(Some((MIN_DRAG_SIZE, MIN_DRAG_SIZE))),
                ..*self
            };
            (resized.target_client(), None)
        };

        let width = (client.0 + frame.0) as i32;
        let height = (client.1 + frame.1) as i32;
        let mut rect = rect;
        // 動かしている辺の反対側を固定する。
        if moves_left(edge) {
            rect.left = rect.right.saturating_sub(width);
        } else {
            rect.right = rect.left.saturating_add(width);
        }
        if moves_top(edge) {
            rect.top = rect.bottom.saturating_sub(height);
        } else {
            rect.bottom = rect.top.saturating_add(height);
        }
        Drag { rect, client, rate }
    }

    /// 縦横比を保ったまま枠を動かしたときの比率を返す。上限と下限が両立しなければ、上限を優先する。
    fn drag_rate(&self, edge: u32, wanted: (u32, u32), limit: (u32, u32)) -> f64 {
        let ratio = |size: (u32, u32)| {
            (
                f64::from(size.0) / f64::from(self.base_size().0),
                f64::from(size.1) / f64::from(self.base_size().1),
            )
        };
        let (horizontal, vertical) = ratio(wanted);
        let rate = if !moves_top(edge) && !moves_bottom(edge) {
            horizontal
        } else if !moves_left(edge) && !moves_right(edge) {
            vertical
        } else {
            horizontal.max(vertical)
        };

        let mut lower = ratio((MIN_DRAG_SIZE, MIN_DRAG_SIZE));
        if let Some(min) = self.min_size.map(ratio) {
            lower = (lower.0.max(min.0), lower.1.max(min.1));
        }
        let mut upper = ratio(limit);
        if let Some(max) = self.max_size.map(ratio) {
            upper = (upper.0.min(max.0), upper.1.min(max.1));
        }
        rate.max(lower.0.max(lower.1)).min(upper.0.min(upper.1))
    }
}

/// 枠をつかんで大きさを変えるときの結果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Drag {
    /// 枠を含めた矩形。
    pub(super) rect: Rect,
    /// クライアント領域の大きさ。
    pub(super) client: (u32, u32),
    /// 画面を合わせるときの、新しい比率。
    pub(super) rate: Option<f64>,
}

/// 上の辺をダブルクリックするなどして、縦に広げるときの`edge`の値。Win32の文書にはなく、原典が扱っている。
const WMSZ_TOP_MAXIMIZE: u32 = 9;

fn moves_left(edge: u32) -> bool {
    matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT)
}

fn moves_right(edge: u32) -> bool {
    matches!(edge, WMSZ_RIGHT | WMSZ_TOPRIGHT | WMSZ_BOTTOMRIGHT)
}

fn moves_top(edge: u32) -> bool {
    matches!(
        edge,
        WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT | WMSZ_TOP_MAXIMIZE
    )
}

fn moves_bottom(edge: u32) -> bool {
    matches!(edge, WMSZ_BOTTOM | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT)
}

/// `size`に`rate`を掛け、原典と同じく端数を切り捨てる。1以上、画面の最大の大きさ以下にする。
///
/// 大きさから求めた比率を掛けたときに、計算誤差で1小さくならないようにする。
fn scale(size: u32, rate: f64) -> u32 {
    ((f64::from(size) * rate + 1e-6) as u32).clamp(1, MAX_SCREEN_SIZE)
}

/// ウィンドウを置く位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Position {
    /// ディスプレイの中央。
    Center,
    /// 今の左上を保つ。
    Keep,
    /// 枠を含めた左上の、画面座標。
    At(i32, i32),
}

/// ウィンドウの様式と、枠を含めた矩形。
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Placement {
    pub(super) style: WINDOW_STYLE,
    pub(super) ex_style: WINDOW_EX_STYLE,
    /// 画面座標で表した矩形。
    pub(super) rect: Rect,
    /// `SetWindowPlacement`に渡す座標で表した、同じ矩形。
    pub(super) workspace_rect: Rect,
}

impl Placement {
    /// `origin`は枠を含めた左上で、`None`なら中央に置く。フルスクリーンでは無視する。
    /// `monitor`はモニター全体、`work`はそこからタスクバーなどを除いた領域。
    pub(super) fn new(
        layout: &Layout,
        origin: Option<(i32, i32)>,
        monitor: Rect,
        work: Rect,
    ) -> Result<Self, OsError> {
        let rect = if layout.window_mode {
            let (width, height) = layout.target_client();
            let client = (width, height + layout.shown_tool_bar_height());
            let frame = layout.frame(client)?;
            match origin {
                Some((left, top)) => {
                    // 座標があふれて大きさが変わらないように、OSが扱える範囲より広い範囲に収める。
                    let limit = |value: i32| value.clamp(i32::MIN / 2, i32::MAX / 2);
                    let (left, top) = (limit(left), limit(top));
                    Rect::new(
                        left,
                        top,
                        left + frame.width() as i32,
                        top + frame.height() as i32,
                    )
                }
                None => center(frame, client, monitor, work),
            }
        } else {
            monitor
        };
        let ex_style = layout.window_ex_style();
        let (x, y) = workspace_offset(ex_style, monitor, work);
        Ok(Self {
            style: layout.window_style(),
            ex_style,
            rect,
            workspace_rect: Rect::new(rect.left - x, rect.top - y, rect.right - x, rect.bottom - y),
        })
    }
}

/// ウィンドウを、`work`の中央に置いたときの矩形を返す。
///
/// `frame`は、クライアント領域の左上を原点とする、枠を含めた矩形。`client`はクライアント領域の大きさ。
/// `monitor`はモニター全体、`work`はそこからタスクバーなどを除いた領域。
///
/// 原典と同じく、クライアント領域が`monitor`の左や上にはみ出すときは、左上を`monitor`に合わせる。
/// 右や下だけにはみ出すときも、原典と異なり、収まる位置に動かす。
fn center(frame: Rect, client: (u32, u32), monitor: Rect, work: Rect) -> Rect {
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

/// `SetWindowPlacement`などが使う座標の原点を、画面座標で返す。
///
/// 作業領域座標を使い、タスクバーが占める幅だけ原点がずれる。`WS_EX_TOOLWINDOW`のウィンドウだけは、
/// 画面座標をそのまま使う。
pub(super) fn workspace_offset(ex_style: WINDOW_EX_STYLE, monitor: Rect, work: Rect) -> (i32, i32) {
    if ex_style.contains(WS_EX_TOOLWINDOW) {
        (0, 0)
    } else {
        (work.left - monitor.left, work.top - monitor.top)
    }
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
    fn 座標があふれる位置でも大きさを保つ() {
        let monitor = Rect::new(0, 0, 1920, 1080);
        let work = Rect::new(60, 40, 1920, 1080);
        let size = |rect: Rect| (rect.width(), rect.height());
        let normal = Placement::new(&layout(), Some((0, 0)), monitor, work).unwrap();
        for value in [i32::MIN, i32::MIN + 1, i32::MAX - 1, i32::MAX] {
            let placed = Placement::new(&layout(), Some((value, value)), monitor, work).unwrap();
            assert_eq!(size(placed.rect), size(normal.rect), "{value}");
            assert_eq!(size(placed.workspace_rect), size(normal.rect), "{value}");
        }
    }

    #[test]
    fn メニューとツールバーを表示する条件() {
        let window = Layout {
            window_mode: true,
            borderless: false,
            menu: true,
            menu_in_full_screen: false,
            tool_bar_height: 28,
            ..layout()
        };
        let shown = |layout: Layout| (layout.shows_menu(), layout.shown_tool_bar_height());
        assert_eq!(shown(window), (true, 28));
        let empty = Layout {
            menu: false,
            menu_in_full_screen: true,
            tool_bar_height: 0,
            ..window
        };
        assert_eq!(shown(empty), (false, 0));
        let borderless = Layout {
            borderless: true,
            ..window
        };
        assert_eq!(shown(borderless), (false, 28));
        let layered = Layout {
            use_layered: true,
            ..window
        };
        assert_eq!(shown(layered), (false, 0));
        let full_screen = Layout {
            window_mode: false,
            ..window
        };
        assert_eq!(shown(full_screen), (false, 0));
        // 境界なし表示の設定は、フルスクリーンでは使わない。
        let with_menu = Layout {
            menu_in_full_screen: true,
            borderless: true,
            ..full_screen
        };
        assert_eq!(shown(with_menu), (true, 0));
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
        // 上と左にタスクバーがあっても、作業領域ではなくモニターに合わせる。
        let work = Rect::new(-1860, 140, 0, 1180);
        assert_eq!(place((1920, 1080), monitor, work), (-1928, 69));
        // 高さ1079: 中央では上が100 + (1080 - 1118) / 2 = 81、クライアント領域が112から1191になり、
        // 下に11はみ出す。
        assert_eq!(place((640, 1079), monitor, monitor).1, 70);
        // モニターに収まっていれば、下のタスクバーに重なっても動かさない。上は100 + (1040 - 1099) / 2。
        let work = Rect::new(-1920, 100, 0, 1140);
        assert_eq!(place((640, 1060), monitor, work).1, 71);
    }

    /// 640×480の画面を等倍で表示する、既定の設定。
    fn layout() -> Layout {
        Layout {
            window_mode: true,
            screen_size: (640, 480),
            emulation_320x240: false,
            display_area: None,
            style: WindowStyleMode::Default,
            resizable: false,
            fit_screen: true,
            extend_rate: (1.0, 1.0),
            client_size: (640, 480),
            borderless: false,
            min_size: None,
            max_size: None,
            maximize_box: false,
            trans_color: None,
            menu: false,
            menu_in_full_screen: false,
            tool_bar_height: 0,
            use_layered: false,
            mouse_transparent: false,
        }
    }

    #[test]
    fn 透明な部分を持つ様式はウィンドウモードだけにする() {
        let trans_color = Some(ColorU8::new(1, 2, 3, 4));
        let (layered, both) = (WS_EX_LAYERED, WS_EX_LAYERED | WS_EX_TRANSPARENT);
        let none = WINDOW_EX_STYLE(0);
        for (trans_color, use_layered, mouse_transparent, expected) in [
            (None, false, false, none),
            (None, false, true, none),
            (trans_color, false, false, layered),
            (None, true, false, layered),
            (trans_color, false, true, both),
            (None, true, true, both),
        ] {
            let window = Layout {
                trans_color,
                use_layered,
                mouse_transparent,
                ..layout()
            };
            assert_eq!(window.window_ex_style(), expected);
            let full_screen = Layout {
                window_mode: false,
                ..window
            };
            assert_eq!(full_screen.window_ex_style(), none);
        }
    }

    #[test]
    fn モードに合わせた様式と矩形を返す() {
        let monitor = Rect::new(0, 0, 1920, 1080);
        // 上に40、左に60のタスクバーがある場合。
        let work = Rect::new(60, 40, 1920, 1080);

        let full_screen = Layout {
            window_mode: false,
            style: WindowStyleMode::ToolWindow,
            borderless: true,
            ..layout()
        };
        let full = Placement::new(&full_screen, Some((5, 6)), monitor, work).unwrap();
        assert_eq!(full.style, WS_POPUP);
        assert_eq!(full.ex_style, WINDOW_EX_STYLE(0));
        assert_eq!(full.rect, monitor);
        assert_eq!(full.workspace_rect, Rect::new(-60, -40, 1860, 1040));

        let window = Placement::new(&layout(), None, monitor, work).unwrap();
        // 枠の幅は環境によるため、余白が左右と上下で同じになることを確かめる。差の1は端数。
        let rect = window.rect;
        assert!(((rect.left - 60) - (1920 - rect.right)).abs() <= 1);
        assert!(((rect.top - 40) - (1080 - rect.bottom)).abs() <= 1);
        assert_eq!(
            window.workspace_rect,
            Rect::new(
                rect.left - 60,
                rect.top - 40,
                rect.right - 60,
                rect.bottom - 40
            )
        );

        // 位置を指定すると、枠を含めた左上がそこに来る。画面の外でも動かさない。
        let placed = Placement::new(&layout(), Some((-50, 7)), monitor, work).unwrap();
        assert_eq!((placed.rect.left, placed.rect.top), (-50, 7));
        assert_eq!(placed.rect.width(), rect.width());
        assert_eq!(placed.rect.height(), rect.height());

        // ツールウィンドウは、`SetWindowPlacement`でも画面座標を使う。
        let tool = Layout {
            style: WindowStyleMode::ToolWindow,
            ..layout()
        };
        let tool = Placement::new(&tool, Some((100, 200)), monitor, work).unwrap();
        assert_eq!(tool.workspace_rect, tool.rect);
    }

    #[test]
    fn 作業領域座標の原点() {
        let monitor = Rect::new(-1920, -1080, 0, 0);
        for (work, expected) in [
            // タスクバーが下、右、上、左にある場合。
            (Rect::new(-1920, -1080, 0, -40), (0, 0)),
            (Rect::new(-1920, -1080, -60, 0), (0, 0)),
            (Rect::new(-1920, -1040, 0, 0), (0, 40)),
            (Rect::new(-1860, -1080, 0, 0), (60, 0)),
        ] {
            assert_eq!(
                workspace_offset(WINDOW_EX_STYLE(0), monitor, work),
                expected
            );
            assert_eq!(workspace_offset(WS_EX_TOOLWINDOW, monitor, work), (0, 0));
        }
    }

    // 期待値は、原典の`WStyle_WindowModeTable`と`WExStyle_WindowModeTable`の値。
    #[test]
    fn 様式の一覧が原典と一致する() {
        const POPUP: u32 = 0x8000_0000;
        const CAPTION: u32 = 0x00C0_0000;
        const SYSMENU: u32 = 0x0008_0000;
        const THICKFRAME: u32 = 0x0004_0000;
        const MINIMIZEBOX: u32 = 0x0002_0000;
        const MAXIMIZEBOX: u32 = 0x0001_0000;
        const TOOLWINDOW: u32 = 0x80;
        use WindowStyleMode::*;
        for (mode, style, ex_style) in [
            (Default, CAPTION | SYSMENU | MINIMIZEBOX, 0),
            (NoTitleBar, SYSMENU, 0),
            (ToolWindow, CAPTION | SYSMENU | MINIMIZEBOX, TOOLWINDOW),
            (ToolWindowNoTitleBar, SYSMENU, TOOLWINDOW),
            (NoMinimizeButton, CAPTION | SYSMENU, 0),
            (
                MaximizeButton,
                CAPTION | SYSMENU | MINIMIZEBOX | MAXIMIZEBOX,
                0,
            ),
            (
                StartMaximized,
                CAPTION | SYSMENU | MINIMIZEBOX | MAXIMIZEBOX,
                0,
            ),
            (TitleBarOnly, CAPTION, 0),
        ] {
            let mut layout = Layout {
                style: mode,
                ..layout()
            };
            assert_eq!(layout.window_style().0, POPUP | style, "{mode:?}");
            assert_eq!(layout.window_ex_style().0, ex_style, "{mode:?}");
            layout.resizable = true;
            assert_eq!(
                layout.window_style().0,
                POPUP | style | THICKFRAME,
                "{mode:?}"
            );
            layout.window_mode = false;
            assert_eq!(layout.window_style().0, POPUP, "{mode:?}");
            assert_eq!(layout.window_ex_style().0, 0, "{mode:?}");
        }
    }

    #[test]
    fn 枠を隠すと枠の幅が0になる() {
        let borderless = Layout {
            borderless: true,
            ..layout()
        };
        assert_eq!(
            borderless.frame((640, 480)).unwrap(),
            Rect::new(0, 0, 640, 480)
        );
        let framed = layout().frame((640, 480)).unwrap();
        assert!(framed.left < 0 && framed.top < 0 && framed.right > 640 && framed.bottom > 480);
    }

    #[test]
    fn 比率を掛けて端数を切り捨てる() {
        assert_eq!(scale(641, 1.5), 961);
        assert_eq!(scale(640, 1.0), 640);
        assert_eq!(scale(3, 0.1), 1);
        assert_eq!(scale(10000, 2.0), 16384);
        assert_eq!(scale(1, f64::MAX), 16384);
        // 大きさから求めた比率では、元の大きさに戻る。
        for screen in [1, 3, 7, 49, 320, 641, 1366, 16384] {
            for size in (1..=16384).step_by(7) {
                let rate = f64::from(size) / f64::from(screen);
                assert_eq!(scale(screen, rate), size, "{screen} {size}");
            }
        }
    }

    #[test]
    fn クライアント領域の大きさを決める() {
        let fit = Layout {
            extend_rate: (1.5, 2.0),
            client_size: (100, 100),
            min_size: Some((2000, 2000)),
            max_size: Some((10, 10)),
            ..layout()
        };
        // 画面を合わせるときは、比率だけで決まる。
        assert_eq!(fit.target_client(), (960, 960));

        let free = |client_size, min_size, max_size| {
            Layout {
                fit_screen: false,
                client_size,
                min_size,
                max_size,
                ..fit
            }
            .target_client()
        };
        assert_eq!(free((300, 200), None, None), (300, 200));
        // 表示する画像より大きくしない。
        assert_eq!(free((961, 2000), None, None), (960, 960));
        assert_eq!(free((300, 200), Some((301, 100)), None), (301, 200));
        assert_eq!(free((300, 200), None, Some((400, 199))), (300, 199));
        // 両立しなければ、最大を優先する。
        assert_eq!(
            free((300, 200), Some((500, 500)), Some((400, 400))),
            (400, 400)
        );
    }

    /// 枠の幅が20、高さが50のウィンドウを、`edge`をつかんで`rect`に変える。
    fn drag(layout: Layout, edge: u32, rect: Rect) -> Drag {
        layout.drag(edge, rect, (20, 50), (1920, 1080))
    }

    #[test]
    fn 縦横比を保って大きさを変える() {
        // 元の矩形は(100, 100)-(760, 630)。期待値は、原典の`WM_SIZING`の式を手で計算した値。
        // 幅が960になると高さは720、高さが720になると幅は960。
        let result = |rect, edge| {
            let drag = drag(layout(), edge, rect);
            assert_eq!(drag.client, (960, 720), "{edge}");
            assert_eq!(drag.rate, Some(1.5), "{edge}");
            drag.rect
        };
        let right_bottom = Rect::new(100, 100, 1080, 870);
        assert_eq!(result(Rect::new(100, 100, 1080, 630), 2), right_bottom);
        assert_eq!(result(Rect::new(100, 100, 760, 870), 6), right_bottom);
        assert_eq!(result(Rect::new(100, 100, 1080, 700), 8), right_bottom);
        assert_eq!(result(Rect::new(100, 100, 800, 870), 8), right_bottom);
        // 左の辺では右と上、上の辺では左と下を固定する。
        assert_eq!(
            result(Rect::new(-220, 100, 760, 630), 1),
            Rect::new(-220, 100, 760, 870)
        );
        assert_eq!(
            result(Rect::new(100, -140, 760, 630), 3),
            Rect::new(100, -140, 1080, 630)
        );
        assert_eq!(
            result(Rect::new(100, -140, 760, 630), 9),
            Rect::new(100, -140, 1080, 630)
        );
        // 角では、向かい側の角を固定する。
        assert_eq!(
            result(Rect::new(-220, 0, 760, 630), 4),
            Rect::new(-220, -140, 760, 630)
        );
        assert_eq!(
            result(Rect::new(100, 0, 1080, 630), 5),
            Rect::new(100, -140, 1080, 630)
        );
        assert_eq!(
            result(Rect::new(-220, 100, 760, 700), 7),
            Rect::new(-220, 100, 760, 870)
        );
    }

    #[test]
    fn 画面を2倍で表示するときも縦横比を保って大きさを変える() {
        let layout = Layout {
            screen_size: (320, 240),
            emulation_320x240: true,
            ..layout()
        };
        // 比率は、画面の2倍の640×480に対する値である。
        let drag = drag(layout, WMSZ_RIGHT, Rect::new(100, 100, 1080, 630));
        assert_eq!((drag.client, drag.rate), ((960, 720), Some(1.5)));
    }

    #[test]
    fn 縦横比を保つときの上限と下限() {
        let client = |layout, width: i32| {
            let result = drag(layout, WMSZ_RIGHT, Rect::new(0, 0, width + 20, 500));
            assert_eq!(result.rect.width(), result.client.0 + 20);
            assert_eq!(result.rect.height(), result.client.1 + 50);
            result.client
        };
        // 指定がなければ、短い辺が16になるまで縮められる。
        assert_eq!(client(layout(), 0), (21, 16));
        assert_eq!(client(layout(), -500), (21, 16));
        // モニターの高さから枠を除いた1030が上限になる。幅は1030 * 640 / 480。
        assert_eq!(client(layout(), 5000), (1373, 1030));

        let limited = Layout {
            min_size: Some((320, 300)),
            max_size: Some((800, 700)),
            ..layout()
        };
        // 最小は高さの300、最大は幅の800で決まる。
        assert_eq!(client(limited, 100), (400, 300));
        assert_eq!(client(limited, 500), (500, 375));
        assert_eq!(client(limited, 900), (800, 600));
        // 縦横比を保つと両立しない場合は、最大を優先する。原典では処理が終わらない。
        let conflict = Layout {
            min_size: Some((1, 400)),
            max_size: Some((320, 480)),
            ..layout()
        };
        assert_eq!(client(conflict, 500), (320, 240));
    }

    #[test]
    fn 画面を合わせないときは縦と横を別に変える() {
        let free = Layout {
            fit_screen: false,
            ..layout()
        };
        let resize = |layout, edge, width, height| {
            let result = drag(layout, edge, Rect::new(0, 0, width + 20, height + 50));
            assert_eq!(result.rate, None);
            assert_eq!(result.rect.width(), result.client.0 + 20);
            assert_eq!(result.rect.height(), result.client.1 + 50);
            result
        };
        let result = resize(free, WMSZ_BOTTOMRIGHT, 300, 200);
        assert_eq!(result.client, (300, 200));
        assert_eq!(result.rect, Rect::new(0, 0, 320, 250));
        // 表示する画像より大きくできない。左上をつかんでいれば、右下を固定する。
        let result = resize(free, WMSZ_TOPLEFT, 700, 500);
        assert_eq!(result.client, (640, 480));
        assert_eq!(result.rect, Rect::new(60, 20, 720, 550));
        assert_eq!(resize(free, WMSZ_RIGHT, 0, 5).client, (16, 16));

        let limited = Layout {
            min_size: Some((8, 100)),
            max_size: Some((500, 9999)),
            ..free
        };
        assert_eq!(resize(limited, WMSZ_BOTTOMRIGHT, 0, 50).client, (8, 100));
        assert_eq!(
            resize(limited, WMSZ_BOTTOMRIGHT, 640, 700).client,
            (500, 480)
        );
    }
}
