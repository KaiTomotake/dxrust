//! 透明な部分を持つウィンドウ(レイヤードウィンドウ)。

use dxrust_core::{BaseImage, ColorData, ColorU8, ImageData, ImageDataMut, ImageError};
use windows::Win32::{
    Foundation::{COLORREF, HWND, POINT, SIZE},
    Graphics::Gdi::{AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION},
    UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow},
};

use super::{WindowState, placement::Position, region::same_rgb};
use crate::{
    DibGraph,
    DibGraphOptions,
    Dx,
    DxBuilder,
    Error,
    WindowError,
    app::Inner,
    error::OsResultExt as _,
    gdi::MemoryDc,
};

/// 画像の成分に、アルファが掛けてあるか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AlphaMode {
    Straight,
    Premultiplied,
}

/// ウィンドウの枠の幅。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Frame {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

/// `image`の周りに、透明な枠を付けたビットマップの画素を作る。成分にはアルファを掛ける。
fn layered_image<D: ImageData>(
    image: &BaseImage<D>,
    mode: AlphaMode,
    frame: Frame,
) -> Result<BaseImage, ImageError> {
    let (width, height) = (image.width(), image.height());
    let mut pixels = BaseImage::new(width, height, ColorData::ARGB8)?;
    image.color_match_blt(image.rect(), &mut pixels, 0, 0, &Default::default())?;
    if mode == AlphaMode::Straight {
        pixels.convert_premul_alpha()?;
    }
    if frame == Frame::default() {
        return Ok(pixels);
    }
    let size = |inner: u32, before: u32, after: u32| {
        inner
            .checked_add(before)
            .and_then(|size| size.checked_add(after))
            .ok_or(ImageError::InvalidSize { width, height })
    };
    let mut framed = BaseImage::new(
        size(width, frame.left, frame.right)?,
        size(height, frame.top, frame.bottom)?,
        ColorData::ARGB8,
    )?;
    pixels.blt(&mut framed, frame.left as i32, frame.top as i32);
    Ok(framed)
}

/// `trans_color`の画素を透明に、ほかを不透明にする。
fn apply_trans_color<D: ImageDataMut>(
    image: &mut BaseImage<D>,
    trans_color: Option<ColorU8>,
) -> Result<(), ImageError> {
    for color in image.color_rows_mut()?.flatten() {
        *color = match trans_color {
            Some(trans_color) if same_rgb(*color, trans_color) => ColorU8::new(0, 0, 0, 0),
            _ => ColorU8 { a: 255, ..*color },
        };
    }
    Ok(())
}

/// ウィンドウを、`image`の大きさと内容にする。位置は変えない。
fn update(hwnd: HWND, image: &BaseImage) -> Result<(), Error> {
    let options = DibGraphOptions {
        color_data: Some(ColorData::ARGB8),
        ..Default::default()
    };
    let bitmap = DibGraph::new(image, &options)?;
    let memory = MemoryDc::new(&bitmap)?;
    let size = SIZE {
        cx: image.width() as i32,
        cy: image.height() as i32,
    };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    // SAFETY: 構造体はすべて、呼び出しの間有効である。`memory`には、`size`と同じ大きさの、
    // 32ビットのビットマップを選択してある。
    unsafe {
        UpdateLayeredWindow(
            hwnd,
            None,
            None,
            Some(&size),
            Some(memory.handle()),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    }
    .os("UpdateLayeredWindow")
    .map_err(WindowError::from)?;
    Ok(())
}

impl WindowState {
    /// 裏画面ではなく、利用者の画像を、透明な部分を持つウィンドウに表示しているか。
    pub(crate) fn shows_layered_image(&self) -> bool {
        self.special.shows_image.get() && self.layout.get().is_layered()
    }

    /// 利用者の画像の代わりに、画面を表示したことを記録する。
    pub(crate) fn forget_layered_image(&self) {
        self.special.shows_image.set(false);
    }
}

impl Inner {
    /// 今の設定で、透明な部分を持つウィンドウになっているか。
    pub(crate) fn is_layered(&self) -> bool {
        self.window.layout.get().is_layered()
    }

    fn window_frame(&self) -> Result<Frame, WindowError> {
        let (window, client) = (self.window.window_rect()?, self.window.client_rect()?);
        Ok(Frame {
            left: client.left.saturating_sub(window.left).max(0) as u32,
            top: client.top.saturating_sub(window.top).max(0) as u32,
            right: window.right.saturating_sub(client.right).max(0) as u32,
            bottom: window.bottom.saturating_sub(client.bottom).max(0) as u32,
        })
    }

    /// 裏画面の透過色の部分を透明にして、ウィンドウに表示する。
    pub(crate) fn show_layered_screen(
        &self,
        image: &mut BaseImage,
        trans_color: Option<ColorU8>,
    ) -> Result<(), Error> {
        let hwnd = self.window.library_hwnd()?;
        apply_trans_color(image, trans_color)?;
        let image = layered_image(image, AlphaMode::Premultiplied, self.window_frame()?)?;
        update(hwnd, &image)?;
        self.window.forget_layered_image();
        Ok(())
    }

    fn update_layered_window<D: ImageData>(
        &self,
        image: &BaseImage<D>,
        mode: AlphaMode,
    ) -> Result<(), Error> {
        let hwnd = self.window.library_hwnd()?;
        let layout = self.window.layout.get();
        if !layout.window_mode || !layout.use_layered {
            return Err(WindowError::NotLayered.into());
        }
        if self.window.is_minimized() {
            return Ok(());
        }
        update(hwnd, &layered_image(image, mode, self.window_frame()?)?)?;
        self.window.special.shows_image.set(true);
        Ok(())
    }
}

/// 透明な部分を持つウィンドウの設定です。
impl DxBuilder {
    /// 裏画面の、色が`trans_color`の部分を透明にします。[`Dx::set_use_back_buffer_trans_color`]を参照してください。
    pub fn use_back_buffer_trans_color(mut self, trans_color: Option<ColorU8>) -> Self {
        self.window.trans_color = trans_color;
        self
    }

    /// 画像でウィンドウの内容を決める関数を使えるようにします。
    /// [`Dx::set_use_update_layered_window_flag`]を参照してください。
    pub fn use_update_layered_window_flag(mut self, use_layered: bool) -> Self {
        self.window.use_layered = use_layered;
        self
    }

    /// 透明な部分を持つウィンドウで、マウスの操作を後ろのウィンドウに渡すかを設定します。
    /// [`Dx::set_use_mouse_event_transparent_window_flag`]を参照してください。
    pub fn use_mouse_event_transparent_window_flag(mut self, transparent: bool) -> Self {
        self.window.mouse_transparent = transparent;
        self
    }
}

/// 透明な部分を持つウィンドウの関数です。
///
/// どれもウィンドウモードで働き、フルスクリーンでは、ウィンドウモードに戻したときに反映します。
/// 枠、タイトルバー、メニュー、ツールバーは表示されません。
///
/// ```no_run
/// # fn main() -> Result<(), dxrust::Error> {
/// use dxrust::{Dx, WindowStyleMode, get_color};
///
/// let green = get_color(0, 255, 0);
/// let dx = Dx::builder()
///     .window_mode(true)
///     .window_style_mode(WindowStyleMode::NoTitleBar)
///     .use_back_buffer_trans_color(Some(green))
///     .init()?;
/// dx.set_background_color(0, 255, 0, 0);
/// let character = dx.load_graph("character.png")?;
/// while dx.process_message()? {
///     dx.clear_draw_screen()?;
///     dx.draw_graph(0, 0, &character, true)?;
///     dx.screen_flip()?;
/// }
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// 裏画面の、色が`trans_color`の部分を透明にして表示するかを設定します。`SetUseBackBufferTransColorFlag`に当たります。
    ///
    /// `Some`にすると、[`Dx::screen_flip`]が、`trans_color`と同じ色の部分を透明に、ほかを不透明にして表示します。
    /// 透明な部分をクリックすると、後ろのウィンドウが受け取ります。アルファは使いません。
    /// 画面の外側の、[`Dx::set_background_color`]の色になる部分も透明にします。
    /// 拡大して表示するときは、[`Dx::set_full_screen_scaling_mode`]の設定によらず、色を補間しません。
    /// `None`(既定値)なら、全体を不透明にして表示します。
    ///
    /// 画面をCPUで読むため、大きい画面では時間がかかります。
    /// 初めに`Some`にしてから次に表示するまで、ウィンドウは見えなくなります。
    ///
    /// # Errors
    ///
    /// ウィンドウがないときと、様式を変えられないとき、利用者が用意したウィンドウのときは[`Error::Window`]を返します。
    #[doc(alias = "SetUseBackBufferTransColorFlag")]
    pub fn set_use_back_buffer_trans_color(
        &self,
        trans_color: Option<ColorU8>,
    ) -> Result<(), Error> {
        let inner = self.enter();
        inner.window.library_hwnd()?;
        let result = inner.change_layout(Position::Keep, |layout| layout.trans_color = trans_color);
        self.enter();
        Ok(result?)
    }

    /// [`Dx::update_layered_window_for_base_image`]などの、画像でウィンドウの内容を決める関数を使えるようにします。
    /// `SetUseUpdateLayerdWindowFlag`に当たります。既定値は`false`です。
    ///
    /// `true`にしてから、これらの関数か[`Dx::screen_flip`]を呼ぶまで、ウィンドウは見えません。
    ///
    /// # Errors
    ///
    /// [`Dx::set_use_back_buffer_trans_color`]と同じです。
    #[doc(alias = "SetUseUpdateLayerdWindowFlag")]
    pub fn set_use_update_layered_window_flag(&self, use_layered: bool) -> Result<(), Error> {
        let inner = self.enter();
        inner.window.library_hwnd()?;
        let result = inner.change_layout(Position::Keep, |layout| layout.use_layered = use_layered);
        self.enter();
        Ok(result?)
    }

    /// 透明な部分を持つウィンドウで、マウスの操作を後ろのウィンドウに渡すかを設定します。
    /// `SetUseMouseEventTransparentWindowFlag`に当たります。
    ///
    /// 既定値は`false`で、透明な部分だけが後ろに渡します。`true`にすると、不透明な部分も渡します。
    /// [`Dx::set_use_back_buffer_trans_color`]か[`Dx::set_use_update_layered_window_flag`]を使う間だけ働きます。
    ///
    /// # Errors
    ///
    /// [`Dx::set_use_back_buffer_trans_color`]と同じです。
    #[doc(alias = "SetUseMouseEventTransparentWindowFlag")]
    pub fn set_use_mouse_event_transparent_window_flag(
        &self,
        transparent: bool,
    ) -> Result<(), Error> {
        let inner = self.enter();
        inner.window.library_hwnd()?;
        let result = inner.change_layout(Position::Keep, |layout| {
            layout.mouse_transparent = transparent;
        });
        self.enter();
        Ok(result?)
    }

    /// ウィンドウの内容を`image`にします。`UpdateLayerdWindowForBaseImage`と`UpdateLayerdWindowForSoftImage`に当たります。
    ///
    /// `image`のアルファに合わせて、後ろのウィンドウが透けます。アルファを持たない画像は不透明です。
    /// クライアント領域は`image`と同じ大きさになります。ウィンドウの左上の位置は変わりません。最小化しているときは何もしません。
    /// 内容は、次に[`Dx::screen_flip`]などで画面を表示するまで残ります。
    /// フルスクリーンからウィンドウモードに戻した後は、もう一度呼んでください。
    ///
    /// 画像の一部だけを使うには、[`BaseImage::derivation`]で切り出したイメージを渡します。
    /// `UpdateLayerdWindowForBaseImageRect`と`UpdateLayerdWindowForSoftImageRect`に当たります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{BaseImage, ColorData, ColorU8, Rect};
    ///
    /// dx.set_use_update_layered_window_flag(true)?;
    /// let mut image = BaseImage::new(200, 100, ColorData::ARGB8)?;
    /// // 半透明の赤。
    /// image.fill(ColorU8::new(255, 0, 0, 128));
    /// dx.update_layered_window_for_base_image(&image)?;
    /// // 左半分だけにする。
    /// dx.update_layered_window_for_base_image(&image.derivation(Rect::new(0, 0, 100, 100))?)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`Dx::set_use_update_layered_window_flag`]で`true`にしていないときと、フルスクリーンのとき: [`WindowError::NotLayered`]
    /// - ウィンドウがないときと、内容を変えられないとき、利用者が用意したウィンドウのとき: [`Error::Window`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - ビットマップを作れないとき: [`Error::Dib`]
    #[doc(alias = "UpdateLayerdWindowForBaseImage")]
    #[doc(alias = "UpdateLayerdWindowForBaseImageRect")]
    #[doc(alias = "UpdateLayerdWindowForSoftImage")]
    #[doc(alias = "UpdateLayerdWindowForSoftImageRect")]
    pub fn update_layered_window_for_base_image<D: ImageData>(
        &self,
        image: &BaseImage<D>,
    ) -> Result<(), Error> {
        let result = self
            .enter()
            .update_layered_window(image, AlphaMode::Straight);
        self.enter();
        result
    }

    /// ウィンドウの内容を、赤、緑、青にアルファを掛けてある`image`にします。
    /// `UpdateLayerdWindowForPremultipliedAlphaBaseImage`と`UpdateLayerdWindowForPremultipliedAlphaSoftImage`に当たります。
    ///
    /// ほかは[`Dx::update_layered_window_for_base_image`]と同じです。
    ///
    /// # Errors
    ///
    /// [`Dx::update_layered_window_for_base_image`]と同じです。
    #[doc(alias = "UpdateLayerdWindowForPremultipliedAlphaBaseImage")]
    #[doc(alias = "UpdateLayerdWindowForPremultipliedAlphaBaseImageRect")]
    #[doc(alias = "UpdateLayerdWindowForPremultipliedAlphaSoftImage")]
    #[doc(alias = "UpdateLayerdWindowForPremultipliedAlphaSoftImageRect")]
    pub fn update_layered_window_for_premultiplied_alpha_base_image<D: ImageData>(
        &self,
        image: &BaseImage<D>,
    ) -> Result<(), Error> {
        let result = self
            .enter()
            .update_layered_window(image, AlphaMode::Premultiplied);
        self.enter();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: u32, pixels: &[[u8; 4]]) -> BaseImage {
        let height = pixels.len() as u32 / width;
        let mut image = BaseImage::new(width, height, ColorData::ARGB8).unwrap();
        for (color, &[r, g, b, a]) in image.color_rows_mut().unwrap().flatten().zip(pixels) {
            *color = ColorU8::new(r, g, b, a);
        }
        image
    }

    fn pixels(image: &BaseImage) -> Vec<[u8; 4]> {
        let colors = image.color_rows().unwrap().flatten();
        colors.map(|c| [c.r, c.g, c.b, c.a]).collect()
    }

    #[test]
    fn 透過色だけを透明にする() {
        // 透過色のアルファは比べない。1つの成分だけが違う色は不透明にする。
        let source = [
            [10, 20, 30, 0],
            [10, 20, 30, 255],
            [11, 20, 30, 0],
            [10, 21, 30, 9],
            [10, 20, 31, 255],
            [0, 0, 0, 0],
        ];
        let mut keyed = image(3, &source);
        apply_trans_color(&mut keyed, Some(ColorU8::new(10, 20, 30, 7))).unwrap();
        let expected = [
            [0, 0, 0, 0],
            [0, 0, 0, 0],
            [11, 20, 30, 255],
            [10, 21, 30, 255],
            [10, 20, 31, 255],
            [0, 0, 0, 255],
        ];
        assert_eq!(pixels(&keyed), expected);

        let mut opaque = image(3, &source);
        apply_trans_color(&mut opaque, None).unwrap();
        assert_eq!(pixels(&opaque), source.map(|[r, g, b, _]| [r, g, b, 255]));
    }

    #[test]
    fn アルファを掛けて枠の分だけ内側に置く() {
        let source = image(2, &[[200, 100, 50, 51], [200, 100, 50, 0]]);
        let frame = Frame {
            left: 1,
            top: 2,
            right: 3,
            bottom: 1,
        };
        // 51 ÷ 255 = 0.2。
        for (mode, colors) in [
            (AlphaMode::Straight, [[40, 20, 10, 51], [0, 0, 0, 0]]),
            (
                AlphaMode::Premultiplied,
                [[200, 100, 50, 51], [200, 100, 50, 0]],
            ),
        ] {
            let plain = layered_image(&source, mode, Frame::default()).unwrap();
            assert_eq!((plain.width(), plain.height()), (2, 1));
            assert_eq!(pixels(&plain), colors);

            let framed = layered_image(&source, mode, frame).unwrap();
            assert_eq!((framed.width(), framed.height()), (6, 4));
            let mut expected = [[0; 4]; 24];
            expected[2 * 6 + 1..2 * 6 + 3].copy_from_slice(&colors);
            assert_eq!(pixels(&framed), expected);
        }
    }

    #[test]
    fn アルファのない画像は不透明にする() {
        let mut source = BaseImage::new(1, 1, ColorData::RGB8).unwrap();
        source.fill(ColorU8::new(1, 2, 3, 0));
        for mode in [AlphaMode::Straight, AlphaMode::Premultiplied] {
            let image = layered_image(&source, mode, Frame::default()).unwrap();
            assert_eq!(pixels(&image), [[1, 2, 3, 255]]);
        }
    }
}
