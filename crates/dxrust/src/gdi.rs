//! GDIのデバイスコンテキストと、画素の転送。

use dxrust_core::{BaseImage, ColorData, ImageData};
use windows::Win32::{
    Foundation::{E_FAIL, HWND},
    Graphics::Gdi::{
        BitBlt,
        CreateCompatibleDC,
        DeleteDC,
        GdiFlush,
        GetDC,
        HDC,
        HGDIOBJ,
        ReleaseDC,
        SRCCOPY,
        SelectObject,
    },
};

use crate::{
    DibGraph,
    DibGraphOptions,
    Error,
    OsError,
    Rect,
    WindowError,
    error::OsResultExt as _,
};

/// ウィンドウのクライアント領域か、画面全体のデバイスコンテキスト。破棄すると解放する。
pub(crate) struct WindowDc {
    hwnd: Option<HWND>,
    dc: HDC,
}

impl WindowDc {
    /// `hwnd`が`None`なら、画面全体のものを得る。
    pub(crate) fn new(hwnd: Option<HWND>) -> Result<Self, WindowError> {
        // SAFETY: 無効なハンドルでは失敗するだけである。
        let dc = unsafe { GetDC(hwnd) };
        if dc.is_invalid() {
            return Err(OsError::new("GetDC", E_FAIL).into());
        }
        Ok(Self { hwnd, dc })
    }

    /// `rect`の画素を読む。`rect`は空でない範囲にする。
    ///
    /// 画面の外の部分の画素は、不定になる。
    pub(crate) fn read(&self, rect: Rect) -> Result<BaseImage, Error> {
        let image = BaseImage::new(rect.width(), rect.height(), ColorData::XRGB8)?;
        let bitmap = new_bitmap(&image)?;
        let memory = MemoryDc::new(&bitmap)?;
        let (width, height) = (rect.width() as i32, rect.height() as i32);
        // SAFETY: どちらのデバイスコンテキストも有効である。
        unsafe {
            BitBlt(
                memory.dc,
                0,
                0,
                width,
                height,
                Some(self.dc),
                rect.left,
                rect.top,
                SRCCOPY,
            )
        }
        .os("BitBlt")
        .map_err(WindowError::from)?;
        drop(memory);
        bitmap.base_image()
    }

    /// `image`を、左上が`(x, y)`になるように書き込む。クライアント領域の外の部分は捨てる。
    pub(crate) fn write<D: ImageData>(
        &self,
        image: &BaseImage<D>,
        (x, y): (i32, i32),
    ) -> Result<(), Error> {
        let bitmap = new_bitmap(image)?;
        let memory = MemoryDc::new(&bitmap)?;
        let (width, height) = (image.width() as i32, image.height() as i32);
        // SAFETY: どちらのデバイスコンテキストも有効である。
        unsafe { BitBlt(self.dc, x, y, width, height, Some(memory.dc), 0, 0, SRCCOPY) }
            .os("BitBlt")
            .map_err(WindowError::from)?;
        Ok(())
    }
}

impl Drop for WindowDc {
    fn drop(&mut self) {
        // SAFETY: `GetDC`で得たものを、同じスレッドで1回だけ解放する。
        unsafe { ReleaseDC(self.hwnd, self.dc) };
    }
}

fn new_bitmap<D: ImageData>(image: &BaseImage<D>) -> Result<DibGraph, Error> {
    let options = DibGraphOptions {
        color_data: Some(ColorData::XRGB8),
        ..Default::default()
    };
    DibGraph::new(image, &options)
}

/// ビットマップを選択した、メモリのデバイスコンテキスト。破棄すると、描画を終わらせてから選択を外す。
pub(crate) struct MemoryDc<'a> {
    dc: HDC,
    old: HGDIOBJ,
    _bitmap: &'a DibGraph,
}

impl<'a> MemoryDc<'a> {
    pub(crate) fn new(bitmap: &'a DibGraph) -> Result<Self, WindowError> {
        // SAFETY: 引数はなく、作ったものは1回だけ解放する。
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return Err(OsError::new("CreateCompatibleDC", E_FAIL).into());
        }
        // SAFETY: どちらも有効で、`bitmap`はほかのデバイスコンテキストに選択されていない。
        let old = unsafe { SelectObject(dc, bitmap.handle().into()) };
        if old.is_invalid() {
            // SAFETY: 上で作ったものを、1回だけ解放する。
            let _ = unsafe { DeleteDC(dc) };
            return Err(OsError::new("SelectObject", E_FAIL).into());
        }
        Ok(Self {
            dc,
            old,
            _bitmap: bitmap,
        })
    }

    pub(crate) fn handle(&self) -> HDC {
        self.dc
    }
}

impl Drop for MemoryDc<'_> {
    fn drop(&mut self) {
        // SAFETY: 所有しているデバイスコンテキストの選択を元に戻し、1回だけ解放する。
        // `GdiFlush`は、後で画素のメモリを直接読めるように、溜まった描画を終わらせる。
        unsafe {
            let _ = GdiFlush();
            SelectObject(self.dc, self.old);
            let _ = DeleteDC(self.dc);
        }
    }
}
