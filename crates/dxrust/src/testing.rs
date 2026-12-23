//! dxrust自身の試験のための機能です。利用者向けではなく、互換性を保証しません。
//!
//! 公開APIから見えない状態を、`tests/`の試験で確かめるために使います。

mod sound;

use std::{cell::Cell, rc::Rc};

use windows::{
    Win32::{
        Foundation::LRESULT,
        Graphics::{
            Direct3D11::{
                D3D11_BIND_VERTEX_BUFFER,
                D3D11_BUFFER_DESC,
                D3D11_CPU_ACCESS_READ,
                D3D11_MAP_READ,
                D3D11_MAPPED_SUBRESOURCE,
                D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_DEFAULT,
                D3D11_USAGE_STAGING,
                ID3D11Buffer,
                ID3D11Texture2D,
            },
            Dxgi::IDXGIDevice1,
        },
        UI::Input::Touch::TOUCHINPUT,
    },
    core::Interface as _,
};

pub use self::sound::{ManualSoundOutput, sound_count, use_missing_sound_device};
use crate::{
    Dx,
    Error,
    FeatureLevel,
    GraphicsError,
    app::Inner,
    error::{OsResultExt as _, required},
    graphics::{Graphics, Screen, compile_present_shaders},
    handle::Handle,
    window::Message,
};

/// 受け取ったメッセージの番号と`wparam`を渡す関数。
pub type MessageHook = Rc<dyn Fn(u32, usize)>;

/// 読み戻した画像。画素は左上から右へ、上から下へ並び、R、G、B、Aの順です。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

impl Image {
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        assert!(x < self.width && y < self.height, "({x}, {y})は画像の外");
        self.pixels[(y * self.width + x) as usize]
    }
}

/// 裏画面を読み戻します。
pub fn read_back_screen(dx: &Dx) -> Result<Image, Error> {
    let graphics = dx.enter().graphics.get()?;
    Ok(read_back(&graphics, &graphics.screen().texture)?)
}

/// 裏画面を、`width`×`height`のウィンドウに表示するときの画像にします。
pub fn compose(dx: &Dx, width: u32, height: u32, window_mode: bool) -> Result<Image, Error> {
    let inner = dx.enter();
    let graphics = inner.graphics.get()?;
    let target = Screen::new(&graphics.device, width, height)?;
    let image = window_mode.then(|| graphics.screen().size());
    graphics.compose(&target, image, &inner.graphics.background_color())?;
    Ok(read_back(&graphics, &target.texture)?)
}

/// 表示用のシェーダーを、指定した機能レベル向けにコンパイルします。
pub fn compile_shaders(level: FeatureLevel) -> Result<(), Error> {
    Ok(compile_present_shaders(level)?)
}

/// スワップチェインとデバイスの実際の状態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Presentation {
    /// 次に表示するバッファの内容。
    pub image: Image,
    /// これまでに表示した回数。
    pub present_count: u32,
    /// `DXGI_SWAP_EFFECT`の値。
    pub swap_effect: i32,
    /// デバイスの作成に使った`D3D11_CREATE_DEVICE_FLAG`の値。
    pub creation_flags: u32,
    /// 先に進められる画面の数。
    pub maximum_frame_latency: u32,
}

/// スワップチェインとデバイスの状態を調べます。
///
/// バッファは2枚あるため、表示した画像を調べるときは、[`SwapEffect::Sequential`](crate::SwapEffect)で
/// 同じ内容を2回表示しておきます。
pub fn presentation(dx: &Dx) -> Result<Presentation, Error> {
    let graphics = dx.enter().graphics.get()?;
    Ok(inspect(&graphics)?)
}

fn inspect(graphics: &Graphics) -> Result<Presentation, GraphicsError> {
    let swap_chain = graphics.swap_chain();
    let device = &graphics.device.device;
    // SAFETY: どれも状態の取得だけで、取得したオブジェクトの参照数は`windows`クレートが管理する。
    unsafe {
        let texture: ID3D11Texture2D = swap_chain.GetBuffer(0).os("GetBuffer")?;
        let dxgi_device: IDXGIDevice1 = device.cast().os("IDXGIDevice1の取得")?;
        Ok(Presentation {
            image: read_back(graphics, &texture)?,
            present_count: swap_chain.GetLastPresentCount().os("GetLastPresentCount")?,
            swap_effect: swap_chain.GetDesc1().os("GetDesc1")?.SwapEffect.0,
            creation_flags: device.GetCreationFlags(),
            maximum_frame_latency: dxgi_device
                .GetMaximumFrameLatency()
                .os("GetMaximumFrameLatency")?,
        })
    }
}

fn read_back(graphics: &Graphics, texture: &ID3D11Texture2D) -> Result<Image, GraphicsError> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: `desc`は書き込み可能である。
    unsafe { texture.GetDesc(&mut desc) };
    let (width, height) = (desc.Width, desc.Height);
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    desc.MiscFlags = 0;

    let device = &graphics.device;
    let mut staging = None;
    // SAFETY: `desc`は有効で、`staging`は書き込み可能である。
    unsafe {
        device
            .device
            .CreateTexture2D(&desc, None, Some(&mut staging))
    }
    .os("CreateTexture2D")?;
    let staging = required(staging, "CreateTexture2D")?;

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    let mut pixels = Vec::with_capacity(width as usize * height as usize);
    // SAFETY: 2つのテクスチャは、同じデバイスで作った、同じ大きさと形式である。
    // `Map`が成功してから`Unmap`まで、`pData`から`RowPitch`ごとに各行の画素を読める。
    unsafe {
        device.context.CopyResource(&staging, texture);
        device
            .context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .os("Map")?;
        for y in 0..height as usize {
            let row = mapped
                .pData
                .cast::<u8>()
                .add(y * mapped.RowPitch as usize)
                .cast::<[u8; 4]>();
            pixels.extend_from_slice(std::slice::from_raw_parts(row, width as usize));
        }
        device.context.Unmap(&staging, 0);
    }
    Ok(Image {
        width,
        height,
        pixels,
    })
}

/// ウィンドウが受け取るメッセージごとに呼ぶ関数を設定します。
pub fn set_message_hook(dx: &Dx, hook: impl Fn(u32, usize) + 'static) {
    *dx.enter().message_hook.borrow_mut() = Some(Rc::new(hook));
}

pub(crate) fn handle_message(inner: &Inner, message: &Message) -> Option<LRESULT> {
    if inner.panics.is_pending() {
        return None;
    }
    // 呼び出す前に借用を手放す。
    let hook = inner.message_hook.borrow().clone();
    if let Some(hook) = hook {
        hook(message.id, message.wparam.0);
    }
    None
}

/// `WM_TOUCH`で`inputs`が届いたときと同じ処理をします。
///
/// タッチパネルがなくても試験できるように、OSから情報を取得する部分だけを省きます。
pub fn record_touch(dx: &Dx, inputs: &[TOUCHINPUT]) {
    dx.enter().record_touch(inputs);
}

struct ProbeResource {
    buffer: ID3D11Buffer,
    dropped: Rc<Cell<u32>>,
}

impl Drop for ProbeResource {
    fn drop(&mut self) {
        self.dropped.set(self.dropped.get() + 1);
    }
}

/// ハンドルの寿命と所有者の照合を確かめるためのハンドル。
#[derive(Clone)]
pub struct Probe(Handle<ProbeResource>);

impl Probe {
    /// `size`バイトのバッファを持つハンドルを作ります。解放されると`dropped`が1増えます。
    pub fn new(dx: &Dx, size: u32, dropped: Rc<Cell<u32>>) -> Result<Self, Error> {
        let inner = dx.enter();
        let graphics = inner.graphics.get()?;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut buffer = None;
        // SAFETY: `desc`は有効で、`buffer`は書き込み可能である。
        unsafe {
            graphics
                .device
                .device
                .CreateBuffer(&desc, None, Some(&mut buffer))
        }
        .os("CreateBuffer")
        .map_err(GraphicsError::from)?;
        let buffer = required(buffer, "CreateBuffer").map_err(GraphicsError::from)?;
        Ok(Self(Handle::new(inner, ProbeResource { buffer, dropped })))
    }

    /// バッファの大きさを返します。
    pub fn size(&self, dx: &Dx) -> Result<u32, Error> {
        let resource = self.0.get(dx.enter())?;
        let mut desc = D3D11_BUFFER_DESC::default();
        // SAFETY: `desc`は書き込み可能である。
        unsafe { resource.buffer.GetDesc(&mut desc) };
        Ok(desc.ByteWidth)
    }
}
