//! ウィンドウの形を決める領域(リージョン)。

use std::path::Path;

use dxrust_core::{BaseImage, ColorU8, ImageData};
use windows::Win32::{
    Foundation::{E_FAIL, HWND, RECT},
    Graphics::Gdi::{
        CombineRgn,
        CreateRectRgn,
        DeleteObject,
        ExtCreateRegion,
        HRGN,
        OffsetRgn,
        RDH_RECTANGLES,
        RGN_ERROR,
        RGN_OR,
        RGNDATA,
        RGNDATAHEADER,
        SetWindowRgn,
    },
};

use crate::{Dx, Error, LoadImageOptions, OsError, WindowError, app::Inner};

/// 1回の`ExtCreateRegion`に渡す矩形の数。
const REGION_RECT_NUM: usize = 2000;

/// 形を表す領域です。DxLibの関数が返す`HRGN`に当たり、破棄すると`DeleteObject`で解放します。
///
/// [`Dx::set_window_rgn`]に渡すと、ウィンドウがその形になります。[`Dx`]とは独立していて、終了後も使えます。
#[doc(alias = "HRGN")]
#[derive(Debug, PartialEq, Eq)]
pub struct WindowRgn(HRGN);

impl WindowRgn {
    /// `width`×`height`の画素のうち、`contains(x, y)`が`true`を返す部分の領域を作ります。`CreateRgnFromGraph`に当たります。
    ///
    /// ```no_run
    /// # fn example() -> Result<(), dxrust::Error> {
    /// use dxrust::WindowRgn;
    ///
    /// // 半径50の円。
    /// let circle = WindowRgn::from_fn(100, 100, |x, y| {
    ///     let (x, y) = (x as f32 - 49.5, y as f32 - 49.5);
    ///     x * x + y * y <= 2500.0
    /// })?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// 領域を作れないときは[`Error::Window`]を返します。
    #[doc(alias = "CreateRgnFromGraph")]
    pub fn from_fn(
        width: u32,
        height: u32,
        mut contains: impl FnMut(u32, u32) -> bool,
    ) -> Result<Self, Error> {
        Self::from_rows(height, |y, runs| {
            let mut start = None;
            for x in 0..width {
                match (contains(x, y), start) {
                    (true, None) => start = Some(x),
                    (false, Some(left)) => {
                        runs.push((left, x));
                        start = None;
                    }
                    _ => {}
                }
            }
            if let Some(left) = start {
                runs.push((left, width));
            }
        })
    }

    /// `image`のうち、色が`trans_color`でない部分の領域を作ります。`CreateRgnFromBaseImage`に当たります。
    ///
    /// どちらのアルファも使いません。
    ///
    /// # Errors
    ///
    /// 領域を作れないときは[`Error::Window`]を返します。
    #[doc(alias = "CreateRgnFromBaseImage")]
    pub fn from_base_image<D: ImageData>(
        image: &BaseImage<D>,
        trans_color: ColorU8,
    ) -> Result<Self, Error> {
        if let Ok(rows) = image.color_rows() {
            let rows: Vec<_> = rows.collect();
            return Self::from_fn(image.width(), image.height(), |x, y| {
                !same_rgb(rows[y as usize][x as usize], trans_color)
            });
        }
        let mut result = Ok(());
        let region = Self::from_fn(image.width(), image.height(), |x, y| {
            match image.get_pixel(x as i32, y as i32) {
                Ok(color) => !same_rgb(color, trans_color),
                Err(error) => {
                    result = Err(error);
                    false
                }
            }
        })?;
        result?;
        Ok(region)
    }

    /// 領域のハンドルを返します。この値を破棄するまで有効です。`DeleteObject`や`SetWindowRgn`に渡さないでください。
    pub fn handle(&self) -> HRGN {
        self.0
    }

    /// 領域の所有権を手放し、ハンドルを返します。使い終わったら`DeleteObject`で解放してください。
    pub fn into_handle(self) -> HRGN {
        std::mem::ManuallyDrop::new(self).0
    }

    fn empty() -> Result<Self, OsError> {
        // SAFETY: 座標を渡すだけである。作ったものは`Drop`で解放する。
        Self::new(unsafe { CreateRectRgn(0, 0, 0, 0) }, "CreateRectRgn")
    }

    fn new(region: HRGN, operation: &'static str) -> Result<Self, OsError> {
        if region.is_invalid() {
            return Err(OsError::new(operation, E_FAIL));
        }
        Ok(Self(region))
    }

    /// 行ごとの範囲から領域を作る。`read(y, runs)`は、左から順に、離れた範囲の左端と右端を加える。
    fn from_rows(
        height: u32,
        mut read: impl FnMut(u32, &mut Vec<(u32, u32)>),
    ) -> Result<Self, Error> {
        let mut builder = RegionBuilder {
            region: Self::empty().map_err(WindowError::from)?,
            rects: Vec::new(),
        };
        // 同じ範囲が続く行は、1つの矩形にまとめる。
        let (mut top, mut current, mut next) = (0, Vec::new(), Vec::new());
        for y in 0..height {
            next.clear();
            read(y, &mut next);
            if next != current {
                builder.push(top, y, &current)?;
                std::mem::swap(&mut current, &mut next);
                top = y;
            }
        }
        builder.push(top, height, &current)?;
        builder.flush().map_err(WindowError::from)?;
        Ok(builder.region)
    }

    fn offset(&self, x: i32, y: i32) -> Result<(), OsError> {
        // SAFETY: 所有している領域を動かすだけである。
        if unsafe { OffsetRgn(self.0, x, y) } == RGN_ERROR {
            return Err(OsError::new("OffsetRgn", E_FAIL));
        }
        Ok(())
    }
}

impl Drop for WindowRgn {
    fn drop(&mut self) {
        // SAFETY: この領域を所有しており、ここで1回だけ解放する。
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

/// 矩形を溜めて、まとめて領域に加える。
struct RegionBuilder {
    region: WindowRgn,
    rects: Vec<RECT>,
}

impl RegionBuilder {
    fn push(&mut self, top: u32, bottom: u32, runs: &[(u32, u32)]) -> Result<(), WindowError> {
        for &(left, right) in runs {
            self.rects.push(RECT {
                left: left as i32,
                top: top as i32,
                right: right as i32,
                bottom: bottom as i32,
            });
            if self.rects.len() == REGION_RECT_NUM {
                self.flush()?;
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), OsError> {
        #[repr(C)]
        struct Data {
            header: RGNDATAHEADER,
            rects: [RECT; REGION_RECT_NUM],
        }
        if self.rects.is_empty() {
            return Ok(());
        }
        let bounds = RECT {
            left: self.rects.iter().map(|rect| rect.left).min().unwrap_or(0),
            top: self.rects.iter().map(|rect| rect.top).min().unwrap_or(0),
            right: self.rects.iter().map(|rect| rect.right).max().unwrap_or(0),
            bottom: self.rects.iter().map(|rect| rect.bottom).max().unwrap_or(0),
        };
        let size = self.rects.len() * size_of::<RECT>();
        let mut data = Box::new(Data {
            header: RGNDATAHEADER {
                dwSize: size_of::<RGNDATAHEADER>() as u32,
                iType: RDH_RECTANGLES,
                nCount: self.rects.len() as u32,
                nRgnSize: size as u32,
                rcBound: bounds,
            },
            rects: [RECT::default(); REGION_RECT_NUM],
        });
        data.rects[..self.rects.len()].copy_from_slice(&self.rects);
        self.rects.clear();
        let bytes = size_of::<RGNDATAHEADER>() + size;
        // SAFETY: `data`は、`RGNDATA`と同じく、見出しの直後に`nCount`個の矩形が並ぶ。`bytes`はその大きさで、
        // `data`に収まる。
        let part = unsafe {
            ExtCreateRegion(
                None,
                bytes as u32,
                std::ptr::from_ref(&*data).cast::<RGNDATA>(),
            )
        };
        let part = WindowRgn::new(part, "ExtCreateRegion")?;
        let region = self.region.0;
        // SAFETY: どちらも、所有している有効な領域である。結果は元の領域に書き込める。
        if unsafe { CombineRgn(Some(region), Some(region), Some(part.0), RGN_OR) } == RGN_ERROR {
            return Err(OsError::new("CombineRgn", E_FAIL));
        }
        Ok(())
    }
}

/// アルファを除いて、同じ色か。
pub(super) fn same_rgb(a: ColorU8, b: ColorU8) -> bool {
    (a.r, a.g, a.b) == (b.r, b.g, b.b)
}

impl Inner {
    fn set_window_rgn(&self, region: Option<WindowRgn>) -> Result<(), WindowError> {
        let hwnd = self.window.hwnd()?;
        let used = region.is_some();
        apply(hwnd, region)?;
        self.window.special.uses_rgn.set(used);
        Ok(())
    }

    /// 設定した領域を外す。利用者のウィンドウを返すときに使う。
    pub(super) fn release_window_rgn(&self) {
        if self.window.special.uses_rgn.take()
            && let Ok(hwnd) = self.window.hwnd()
        {
            // 終了処理を続けるため、外せなくても無視する。
            let _ = apply(hwnd, None);
        }
    }

    fn update_trans_color_window_rgn(&self, trans_color: ColorU8) -> Result<(), Error> {
        let Some(image) = self.client_image(trans_color)? else {
            return Ok(());
        };
        let region = WindowRgn::from_base_image(&image, trans_color)?;
        let (window, client) = (self.window.window_rect()?, self.window.client_rect()?);
        region
            .offset(client.left - window.left, client.top - window.top)
            .map_err(WindowError::from)?;
        Ok(self.set_window_rgn(Some(region))?)
    }
}

fn apply(hwnd: HWND, region: Option<WindowRgn>) -> Result<(), OsError> {
    let handle = region.as_ref().map(|region| region.0);
    // SAFETY: このスレッドのウィンドウに、所有している領域を渡す。成功すると、所有権はOSに移る。
    if unsafe { SetWindowRgn(hwnd, handle, true) } == 0 {
        return Err(OsError::new("SetWindowRgn", E_FAIL));
    }
    if let Some(region) = region {
        region.into_handle();
    }
    Ok(())
}

/// ウィンドウの形の関数です。
///
/// ウィンドウがないときと、設定に失敗したときは[`Error::Window`]を返します。
impl Dx {
    /// ウィンドウの形を設定します。`None`なら、元の四角形に戻します。
    ///
    /// 領域の外は、表示されず、クリックしても後ろのウィンドウが受け取ります。座標は、枠を含めたウィンドウの左上からの位置です。
    /// 枠がなければ、クライアント領域の左上と同じです([`WindowStyleMode::NoTitleBar`](crate::WindowStyleMode::NoTitleBar))。
    ///
    /// 設定した形は、ウィンドウの大きさを変えても、フルスクリーンにしても変わりません。
    #[doc(alias = "SetWindowRgn")]
    pub fn set_window_rgn(&self, region: Option<WindowRgn>) -> Result<(), Error> {
        let result = self.enter().set_window_rgn(region);
        self.enter();
        Ok(result?)
    }

    /// 画像ファイルの、黒(赤、緑、青がすべて0)でない部分を、ウィンドウの形にします。`SetWindowRgnGraph`に当たります。
    ///
    /// アルファは使いません。座標などは[`Dx::set_window_rgn`]と同じです。
    ///
    /// # Errors
    ///
    /// 画像を読めないときは、[`Dx::create_base_image_to_file`]と同じエラーを返します。形は変わりません。
    #[doc(alias = "SetWindowRgnGraph")]
    #[doc(alias = "SetWindowRgnGraphWithStrLen")]
    pub fn set_window_rgn_graph(&self, path: impl AsRef<Path>) -> Result<(), Error> {
        self.enter().window.hwnd()?;
        let image = self.create_base_image_to_file(path, &LoadImageOptions::default())?;
        let region = WindowRgn::from_base_image(&image, ColorU8::new(0, 0, 0, 0))?;
        self.set_window_rgn(Some(region))
    }

    /// 裏画面の、色が`trans_color`でない部分を、ウィンドウの形にします。`UpdateTransColorWindowRgn`に当たります。
    ///
    /// ウィンドウで表示する位置と大きさに合わせます。枠、タイトルバー、メニュー、ツールバーは表示されなくなります。
    /// 最小化しているときは何もしません。描いたものに合わせて形を変えるには、描くたびに呼びます。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のときと、先に呼んだ描画に失敗したときは[`Error::Graphics`]も返します。
    #[doc(alias = "UpdateTransColorWindowRgn")]
    pub fn update_trans_color_window_rgn(&self, trans_color: ColorU8) -> Result<(), Error> {
        let result = self.enter().update_trans_color_window_rgn(trans_color);
        self.enter();
        result
    }

    /// ウィンドウの形を設定しているかを返します。`GetUseWindowRgnFlag`に当たります。
    #[doc(alias = "GetUseWindowRgnFlag")]
    pub fn use_window_rgn_flag(&self) -> bool {
        self.enter().window.special.uses_rgn.get()
    }
}
