//! スワップチェインと垂直同期。

use std::cell::RefCell;

use windows::Win32::{
    Foundation::HWND,
    Graphics::{
        Dxgi::{
            Common::{DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC},
            DXGI_ERROR_DEVICE_HUNG,
            DXGI_ERROR_DEVICE_REMOVED,
            DXGI_ERROR_DEVICE_RESET,
            DXGI_MWA_NO_ALT_ENTER,
            DXGI_MWA_NO_WINDOW_CHANGES,
            DXGI_PRESENT,
            DXGI_SCALING_STRETCH,
            DXGI_SWAP_CHAIN_DESC1,
            DXGI_SWAP_CHAIN_FLAG,
            DXGI_SWAP_EFFECT,
            DXGI_SWAP_EFFECT_DISCARD,
            DXGI_SWAP_EFFECT_FLIP_DISCARD,
            DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            DXGI_SWAP_EFFECT_SEQUENTIAL,
            DXGI_USAGE_RENDER_TARGET_OUTPUT,
            IDXGIOutput,
            IDXGISwapChain1,
        },
        Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow},
    },
};

use super::{
    device::Device,
    screen::{SCREEN_FORMAT, Screen},
};
use crate::{
    GraphicsError,
    error::{OsError, OsResultExt as _},
};

/// 裏画面を表示する方式です。DxLibの`DX_SWAP_EFFECT_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SwapEffect {
    /// `DXGI_SWAP_EFFECT_DISCARD`。DxLibと同じ既定値です。
    #[default]
    Discard,
    /// `DXGI_SWAP_EFFECT_SEQUENTIAL`。
    Sequential,
    /// `DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`。
    FlipSequential,
    /// `DXGI_SWAP_EFFECT_FLIP_DISCARD`。
    FlipDiscard,
}

impl SwapEffect {
    fn to_dxgi(self) -> DXGI_SWAP_EFFECT {
        match self {
            Self::Discard => DXGI_SWAP_EFFECT_DISCARD,
            Self::Sequential => DXGI_SWAP_EFFECT_SEQUENTIAL,
            Self::FlipSequential => DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            Self::FlipDiscard => DXGI_SWAP_EFFECT_FLIP_DISCARD,
        }
    }
}

pub(super) struct SwapChain {
    swap_chain: IDXGISwapChain1,
    hwnd: HWND,
    /// 書き込み先のバッファ。大きさを変える前に手放す必要がある。
    buffer: RefCell<Option<Screen>>,
}

impl SwapChain {
    pub(super) fn new(
        device: &Device,
        hwnd: HWND,
        client: (u32, u32),
        effect: SwapEffect,
    ) -> Result<Self, GraphicsError> {
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: client.0.max(1),
            Height: client.1.max(1),
            Format: SCREEN_FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: effect.to_dxgi(),
            ..Default::default()
        };
        // SAFETY: `hwnd`は呼び出し側が作った有効なウィンドウで、`desc`は呼び出しの間有効である。
        let swap_chain = unsafe {
            device
                .factory
                .CreateSwapChainForHwnd(&device.device, hwnd, &desc, None, None)
        }
        .os("CreateSwapChainForHwnd")?;
        // 画面モードの切り替えは、OSに任せずライブラリが行う。
        // SAFETY: スワップチェインを作ったファクトリーと、有効なウィンドウを渡している。
        unsafe {
            device
                .factory
                .MakeWindowAssociation(hwnd, DXGI_MWA_NO_WINDOW_CHANGES | DXGI_MWA_NO_ALT_ENTER)
        }
        .os("MakeWindowAssociation")?;
        Ok(Self {
            swap_chain,
            hwnd,
            buffer: RefCell::new(None),
        })
    }

    /// 次に表示するバッファを、クライアント領域の大きさにして返す。
    ///
    /// 最小化などで大きさが0のときは、直前の大きさを保つ。
    pub(super) fn buffer(
        &self,
        device: &Device,
        client: (u32, u32),
    ) -> Result<Screen, GraphicsError> {
        // SAFETY: 引数のない取得で、戻り値を複製して受け取る。
        let desc = unsafe { self.swap_chain.GetDesc1() }.os("IDXGISwapChain1::GetDesc1")?;
        let mut size = (desc.Width, desc.Height);
        if client.0 != 0 && client.1 != 0 && client != size {
            self.buffer.replace(None);
            // SAFETY: 引数はない。バッファを参照しているビューを、パイプラインから外す。
            unsafe { device.context.ClearState() };
            // SAFETY: バッファへの参照は、上で手放した。枚数と形式は変えない。
            let resized = unsafe {
                self.swap_chain.ResizeBuffers(
                    0,
                    client.0,
                    client.1,
                    DXGI_FORMAT_UNKNOWN,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )
            };
            resized.map_err(|error| device_error(device, "ResizeBuffers", error.code()))?;
            size = client;
        }

        let cached = self.buffer.borrow().clone();
        if let Some(buffer) = cached {
            return Ok(buffer);
        }
        // SAFETY: Direct3D 11のスワップチェインでは、番号0が常に次に表示するバッファを表す。
        let texture = unsafe { self.swap_chain.GetBuffer(0) }.os("IDXGISwapChain::GetBuffer")?;
        let buffer = Screen::from_texture(device, texture, size.0, size.1)?;
        self.buffer.replace(Some(buffer.clone()));
        Ok(buffer)
    }

    pub(super) fn present(&self, device: &Device, wait_vsync: bool) -> Result<(), GraphicsError> {
        // SAFETY: このスレッドが所有するスワップチェインを、即時コンテキストのスレッドから表示する。
        let result = unsafe {
            self.swap_chain
                .Present(u32::from(wait_vsync), DXGI_PRESENT(0))
        };
        // ウィンドウが隠れていることなどを示す`DXGI_STATUS_…`は、成功に含まれる。
        if result.is_err() {
            return Err(device_error(device, "Present", result));
        }
        Ok(())
    }

    /// ウィンドウを表示しているディスプレイの垂直同期を待つ。
    pub(super) fn wait_vblank(&self, device: &Device) -> Result<(), GraphicsError> {
        let output = self.output(device)?;
        // SAFETY: 引数はなく、有効な出力に対する待機である。
        unsafe { output.WaitForVBlank() }.os("WaitForVBlank")?;
        Ok(())
    }

    fn output(&self, device: &Device) -> Result<IDXGIOutput, GraphicsError> {
        // SAFETY: 引数はなく、所有しているスワップチェインから取得する。
        if let Ok(output) = unsafe { self.swap_chain.GetContainingOutput() } {
            return Ok(output);
        }
        // WARPなど、描画するアダプターにディスプレイがつながっていない場合は、ほかのアダプターから探す。
        // SAFETY: ウィンドウの位置を調べるだけで、必ずいずれかのモニターが返る。
        let monitor = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        device
            .find_output(monitor)?
            .ok_or(GraphicsError::OutputNotFound)
    }
}

/// デバイスが失われたことによる失敗を、ほかの失敗と区別する。
fn device_error(
    device: &Device,
    operation: &'static str,
    code: windows::core::HRESULT,
) -> GraphicsError {
    if [
        DXGI_ERROR_DEVICE_REMOVED,
        DXGI_ERROR_DEVICE_RESET,
        DXGI_ERROR_DEVICE_HUNG,
    ]
    .contains(&code)
    {
        // SAFETY: 引数はなく、デバイスが失われた後も呼べる。
        let reason = unsafe { device.device.GetDeviceRemovedReason() };
        let code = reason.err().map_or(code, |error| error.code());
        GraphicsError::DeviceLost(OsError::new(operation, code))
    } else {
        OsError::new(operation, code).into()
    }
}
