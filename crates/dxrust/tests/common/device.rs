//! グラフィックスデバイスを作り直す試験の共通処理。

use dxrust::{
    Dx,
    testing::lose_device,
    windows::{
        Win32::Graphics::{Direct3D11::ID3D11Device, Dxgi::DXGI_ERROR_DEVICE_REMOVED},
        core::Interface,
    },
};

/// デバイスを失わせ、`screen_flip`で作り直す。
#[track_caller]
pub fn recover(dx: &Dx) {
    lose_device(dx, DXGI_ERROR_DEVICE_REMOVED).unwrap();
    dx.screen_flip().unwrap();
}

/// デバイスを作り直した後に残る、前のデバイスの参照の数。
///
/// デバイスに属するオブジェクトは、それぞれデバイスの参照を持つため、手放していないものがあると増える。
#[track_caller]
pub fn references_after_recovery(dx: &Dx) -> u32 {
    let device = dx.direct3d11_device().unwrap();
    recover(dx);
    let release = Interface::vtable(&device).base__.Release;
    let device: *mut std::ffi::c_void = ID3D11Device::into_raw(device);
    // SAFETY: `device`の参照を1つ持っていて、その参照を手放す。以後は使わない。
    unsafe { release(device) }
}
