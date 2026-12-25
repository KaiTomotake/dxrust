//! 試験用のウィンドウと、GDIでの画面の読み取り。

use std::{
    cell::RefCell,
    os::windows::ffi::OsStrExt as _,
    path::Path,
    sync::Once,
    time::{Duration, Instant},
};

use dxrust::{
    Dx,
    Rect,
    testing::Image,
    windows::{
        Win32::{
            Foundation::{COLORREF, HGLOBAL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
            Graphics::Gdi::{
                BI_RGB,
                BITMAPINFO,
                BITMAPINFOHEADER,
                BeginPaint,
                BitBlt,
                ClientToScreen,
                CreateCompatibleBitmap,
                CreateCompatibleDC,
                CreateSolidBrush,
                DIB_RGB_COLORS,
                DeleteDC,
                DeleteObject,
                EndPaint,
                FillRect,
                GdiFlush,
                GetDC,
                GetDIBits,
                PAINTSTRUCT,
                ReleaseDC,
                SRCCOPY,
                SelectObject,
            },
            System::{
                LibraryLoader::GetModuleHandleW,
                Memory::{GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock},
            },
            UI::{
                Shell::DROPFILES,
                WindowsAndMessaging::{
                    CreateWindowExW,
                    DefWindowProcW,
                    DestroyWindow,
                    GWL_EXSTYLE,
                    GWL_STYLE,
                    GWLP_USERDATA,
                    GetClientRect,
                    GetWindowLongPtrW,
                    GetWindowRect,
                    HWND_TOPMOST,
                    RegisterClassW,
                    SWP_NOACTIVATE,
                    SWP_NOMOVE,
                    SWP_NOSIZE,
                    SendMessageW,
                    SetWindowLongPtrW,
                    SetWindowPos,
                    WINDOW_EX_STYLE,
                    WINDOW_STYLE,
                    WM_DROPFILES,
                    WM_PAINT,
                    WNDCLASSW,
                    WS_POPUP,
                    WS_VISIBLE,
                },
            },
        },
        core::w,
    },
};

use super::graph::Rgba;

thread_local! {
    /// 試験用のウィンドウに届いたメッセージ。
    static RECEIVED: RefCell<Vec<(isize, u32, usize)>> = const { RefCell::new(Vec::new()) };
}

/// 1つの色で塗った、試験用のウィンドウ。破棄するとウィンドウも破棄する。
pub struct ColorWindow(pub HWND);

unsafe extern "system" fn color_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    RECEIVED.with_borrow_mut(|messages| messages.push((hwnd.0 as isize, message, wparam.0)));
    // SAFETY: このウィンドウへのメッセージの処理である。作ったブラシは、使った後に解放する。
    unsafe {
        if message == WM_PAINT {
            let mut paint = PAINTSTRUCT::default();
            let mut rect = RECT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            GetClientRect(hwnd, &mut rect).unwrap();
            let brush = CreateSolidBrush(COLORREF(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u32));
            FillRect(dc, &rect, brush);
            let _ = DeleteObject(brush.into());
            let _ = EndPaint(hwnd, &paint);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

impl ColorWindow {
    /// 枠のないウィンドウを、画面座標の`rect`に表示する。
    pub fn new(rect: Rect, color: Rgba) -> Self {
        Self::with_style(rect, color, WS_POPUP | WS_VISIBLE, None)
    }

    pub fn with_style(
        rect: Rect,
        [r, g, b, _]: Rgba,
        style: WINDOW_STYLE,
        parent: Option<HWND>,
    ) -> Self {
        static REGISTER: Once = Once::new();
        let class_name = w!("dxrustの試験の色");
        // SAFETY: 名前は終端付きで、プロシージャは正しい型である。
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None).unwrap().into();
            REGISTER.call_once(|| {
                let class = WNDCLASSW {
                    lpfnWndProc: Some(color_window_proc),
                    hInstance: instance,
                    lpszClassName: class_name,
                    ..Default::default()
                };
                assert_ne!(RegisterClassW(&class), 0);
            });
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("dxrustの試験"),
                style,
                rect.left,
                rect.top,
                rect.width() as i32,
                rect.height() as i32,
                parent,
                None,
                Some(instance),
                None,
            )
        }
        .unwrap();
        // SAFETY: このウィンドウの、このクラスだけが使う値である。
        unsafe {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                i32::from_le_bytes([r, g, b, 0]) as isize,
            );
        }
        let window = Self(hwnd);
        window.paint();
        window
    }

    /// 塗り直す。
    pub fn paint(&self) {
        redraw(self.0);
    }

    /// 前に呼んだ後に、プロシージャに届いた`message`の`wparam`を返す。
    pub fn take_messages(&self, message: u32) -> Vec<usize> {
        RECEIVED.with_borrow_mut(|messages| {
            let mut found = Vec::new();
            messages.retain(|&(hwnd, id, wparam)| {
                let matches = hwnd == self.0.0 as isize && id == message;
                if matches {
                    found.push(wparam);
                }
                !matches
            });
            found
        })
    }
}

impl Drop for ColorWindow {
    fn drop(&mut self) {
        // SAFETY: このスレッドが作ったウィンドウである。すでに破棄されていれば、失敗するだけである。
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// `WM_PAINT`を、戻る前に処理させる。
pub fn redraw(hwnd: HWND) {
    use dxrust::windows::Win32::Graphics::Gdi::{RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow};
    // SAFETY: 描き直させるだけである。
    let _ = unsafe { RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW) };
}

pub fn handle(dx: &Dx) -> HWND {
    dx.main_window_handle().unwrap()
}

/// ほかのウィンドウに隠れないように、最も手前に置く。画面の画素を読む前に使う。
pub fn bring_to_top(hwnd: HWND) {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
    // SAFETY: 有効なウィンドウの、重なりの順だけを変える。
    unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) }.unwrap();
}

pub fn to_rect(rect: RECT) -> Rect {
    Rect::new(rect.left, rect.top, rect.right, rect.bottom)
}

pub fn window_rect(hwnd: HWND) -> Rect {
    let mut rect = RECT::default();
    // SAFETY: `rect`は書き込み可能である。
    unsafe { GetWindowRect(hwnd, &mut rect) }.unwrap();
    to_rect(rect)
}

/// クライアント領域の矩形を、画面座標で返す。
pub fn client_rect(hwnd: HWND) -> Rect {
    let mut rect = RECT::default();
    let mut origin = POINT::default();
    // SAFETY: どちらも読み書き可能である。
    unsafe {
        GetClientRect(hwnd, &mut rect).unwrap();
        assert!(ClientToScreen(hwnd, &mut origin).as_bool());
    }
    Rect::new(
        origin.x,
        origin.y,
        origin.x + rect.right,
        origin.y + rect.bottom,
    )
}

pub fn style(hwnd: HWND) -> u32 {
    // SAFETY: 様式を読むだけである。
    unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 }
}

pub fn ex_style(hwnd: HWND) -> u32 {
    // SAFETY: 様式を読むだけである。
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 }
}

/// ポインターを含まないメッセージを送る。
pub fn send(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: ポインターを含まないメッセージだけを送る。
    unsafe { SendMessageW(hwnd, message, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }.0
}

/// `hwnd`のクライアント領域か、画面全体の`rect`の画素を読む。
pub fn read_pixels(hwnd: Option<HWND>, rect: Rect) -> Image {
    let (width, height) = (rect.width() as i32, rect.height() as i32);
    let mut pixels = vec![[0; 4]; (width * height) as usize];
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: 作ったものは、使った後に解放する。`pixels`は、`info`で指定した大きさを書き込める。
    unsafe {
        let _ = GdiFlush();
        let source = GetDC(hwnd);
        let memory = CreateCompatibleDC(Some(source));
        let bitmap = CreateCompatibleBitmap(source, width, height);
        let old = SelectObject(memory, bitmap.into());
        BitBlt(
            memory,
            0,
            0,
            width,
            height,
            Some(source),
            rect.left,
            rect.top,
            SRCCOPY,
        )
        .unwrap();
        SelectObject(memory, old);
        let lines = GetDIBits(
            memory,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        assert_eq!(lines, height);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(hwnd, source);
    }
    for pixel in &mut pixels {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    Image {
        width: width as u32,
        height: height as u32,
        pixels,
    }
}

/// 画面の`rect`が、`matches`の条件を満たすまで待ち、読んだ画素を返す。
///
/// OSは、ウィンドウの内容を遅れて画面に合成する。3秒待っても満たさなければ、最後に読んだ画素を返す。
pub fn wait_screen(rect: Rect, matches: impl Fn(&Image) -> bool) -> Image {
    let limit = Instant::now() + Duration::from_secs(3);
    loop {
        let image = read_pixels(None, rect);
        if matches(&image) || Instant::now() > limit {
            return image;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `WM_DROPFILES`を送り、渡したメモリを返す。受け取った側が処理すると、メモリは解放されている。
pub fn drop_files(hwnd: HWND, paths: &[&Path]) -> HGLOBAL {
    let mut names: Vec<u16> = Vec::new();
    for path in paths {
        names.extend(path.as_os_str().encode_wide());
        names.push(0);
    }
    names.push(0);
    let header = size_of::<DROPFILES>();
    // SAFETY: 見出しと名前が入る大きさを確保し、固定している間に書き込む。受け取った側が解放する。
    let drop = unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, header + names.len() * 2).unwrap();
        let address = GlobalLock(memory).cast::<u8>();
        address.cast::<DROPFILES>().write_unaligned(DROPFILES {
            pFiles: header as u32,
            pt: POINT { x: 1, y: 2 },
            fNC: false.into(),
            fWide: true.into(),
        });
        address
            .add(header)
            .copy_from_nonoverlapping(names.as_ptr().cast(), names.len() * 2);
        let _ = GlobalUnlock(memory);
        memory
    };
    send(hwnd, WM_DROPFILES, drop.0 as usize, 0);
    drop
}
