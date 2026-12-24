//! トゥーンレンダリングで使う、ライブラリが持つ画像。

use std::cell::OnceCell;

use windows::Win32::Graphics::{
    Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE,
        D3D11_SUBRESOURCE_DATA,
        D3D11_TEXTURE2D_DESC,
        D3D11_TEXTURE3D_DESC,
        D3D11_USAGE_IMMUTABLE,
        ID3D11ShaderResourceView,
    },
    Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
};

use super::{Graphics, device::Device};
use crate::{
    GraphicsError,
    error::{OsResultExt as _, required},
};

/// グラデーションの画像の幅。
const GRAD_WIDTH: u32 = 256;
/// グラデーションの画像の高さ。
const GRAD_HEIGHT: u32 = 8;
/// `ToonTextures::vivid`の、1つの辺の画素の数。
const VIVID_SIZE: u32 = 128;
/// `ToonTextures::vivid`で、どの成分の座標もこれより小さい画素を、白にする。
const VIVID_DARK_SIZE: u32 = 8;

/// ライブラリが持つ画像。
pub(super) struct ToonTextures {
    /// 4段階の明るさに分ける、標準のグラデーション。
    pub(super) steps: ID3D11ShaderResourceView,
    /// 黒から白へ滑らかに変わるグラデーション。
    pub(super) gradation: ID3D11ShaderResourceView,
    /// 最初に使うときに作る。
    vivid: OnceCell<ID3D11ShaderResourceView>,
}

/// 左から`x`番目の画素の、標準のグラデーションの明るさ。
fn step_brightness(x: u32) -> u8 {
    [0, 85, 170, 255][(x / 64) as usize]
}

/// 座標が`[r, g, b]`の画素の色。座標の表す色を、最も大きい成分が最大になる明るさにしたもの。
fn vivid_color(position: [u32; 3]) -> [u8; 4] {
    let largest = position.into_iter().max().unwrap_or_default();
    if largest < VIVID_DARK_SIZE {
        return [255; 4];
    }
    let [r, g, b] = position.map(|value| (value * 255 / largest) as u8);
    [r, g, b, 255]
}

impl ToonTextures {
    fn new(device: &Device) -> Result<Self, GraphicsError> {
        Ok(Self {
            steps: create_grad(device, step_brightness)?,
            gradation: create_grad(device, |x| x as u8)?,
            vivid: OnceCell::new(),
        })
    }

    /// 色の赤、緑、青を座標にして読むと、その色の、最も明るい色になる3次元の画像。
    pub(super) fn vivid(
        &self,
        device: &Device,
    ) -> Result<&ID3D11ShaderResourceView, GraphicsError> {
        if let Some(view) = self.vivid.get() {
            return Ok(view);
        }
        let view = create_vivid(device)?;
        Ok(self.vivid.get_or_init(|| view))
    }
}

impl Graphics {
    /// トゥーンレンダリングで使う画像を返す。なければ作る。
    pub(super) fn toon_textures(&self) -> Result<&ToonTextures, GraphicsError> {
        if let Some(textures) = self.toon_textures.get() {
            return Ok(textures);
        }
        let textures = ToonTextures::new(&self.device)?;
        Ok(self.toon_textures.get_or_init(|| textures))
    }
}

/// 横の位置だけで明るさが決まる、灰色の画像を作る。
fn create_grad(
    device: &Device,
    brightness: impl Fn(u32) -> u8,
) -> Result<ID3D11ShaderResourceView, GraphicsError> {
    let row: Vec<[u8; 4]> = (0..GRAD_WIDTH)
        .map(|x| {
            let value = brightness(x);
            [value, value, value, 255]
        })
        .collect();
    let pixels = row.repeat(GRAD_HEIGHT as usize);
    let desc = D3D11_TEXTURE2D_DESC {
        Width: GRAD_WIDTH,
        Height: GRAD_HEIGHT,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: size_of_val(row.as_slice()) as u32,
        SysMemSlicePitch: 0,
    };
    let mut texture = None;
    let mut view = None;
    // SAFETY: `data`は、`desc`の大きさの画素を指し、呼び出しの間有効である。
    // ビューは、同じデバイスで作り、シェーダーから参照できる設定にしたテクスチャに作る。
    unsafe {
        device
            .device
            .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
            .os("CreateTexture2D")?;
        let texture = required(texture, "CreateTexture2D")?;
        device
            .device
            .CreateShaderResourceView(&texture, None, Some(&mut view))
            .os("CreateShaderResourceView")?;
    }
    Ok(required(view, "CreateShaderResourceView")?)
}

fn create_vivid(device: &Device) -> Result<ID3D11ShaderResourceView, GraphicsError> {
    let axis = 0..VIVID_SIZE;
    let pixels: Vec<[u8; 4]> = (axis.clone())
        .flat_map(|b| axis.clone().map(move |g| (g, b)))
        .flat_map(|(g, b)| axis.clone().map(move |r| vivid_color([r, g, b])))
        .collect();
    let desc = D3D11_TEXTURE3D_DESC {
        Width: VIVID_SIZE,
        Height: VIVID_SIZE,
        Depth: VIVID_SIZE,
        MipLevels: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let row_byte = VIVID_SIZE * size_of::<[u8; 4]>() as u32;
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: row_byte,
        SysMemSlicePitch: row_byte * VIVID_SIZE,
    };
    let mut texture = None;
    let mut view = None;
    // SAFETY: `data`は、`desc`の大きさの画素を指し、呼び出しの間有効である。
    // ビューは、同じデバイスで作り、シェーダーから参照できる設定にしたテクスチャに作る。
    unsafe {
        device
            .device
            .CreateTexture3D(&desc, Some(&data), Some(&mut texture))
            .os("CreateTexture3D")?;
        let texture = required(texture, "CreateTexture3D")?;
        device
            .device
            .CreateShaderResourceView(&texture, None, Some(&mut view))
            .os("CreateShaderResourceView")?;
    }
    Ok(required(view, "CreateShaderResourceView")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 標準のグラデーションは64画素ずつ4段階になる() {
        // 原典の`MV1_SetupToonTexture`などの値。
        for (x, expected) in [
            (0, 0),
            (63, 0),
            (64, 85),
            (127, 85),
            (128, 170),
            (191, 170),
            (192, 255),
            (255, 255),
        ] {
            assert_eq!(step_brightness(x), expected, "{x}");
        }
    }

    #[test]
    fn 座標の表す色を最も明るくする() {
        for (position, [r, g, b]) in [
            ([0, 0, 0], [255, 255, 255]),
            ([7, 7, 0], [255, 255, 255]),
            ([8, 0, 0], [255, 0, 0]),
            ([0, 4, 8], [0, 127, 255]),
            ([127, 0, 127], [255, 0, 255]),
            ([100, 50, 25], [255, 127, 63]),
        ] {
            assert_eq!(vivid_color(position), [r, g, b, 255], "{position:?}");
        }
    }
}
