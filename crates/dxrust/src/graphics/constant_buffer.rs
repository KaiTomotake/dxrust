//! 利用者のシェーダーに値を渡す定数バッファ。

use std::{cell::RefCell, fmt};

use dxrust_core::{
    ColorF,
    Error as CoreError,
    math::{Float2, Float4, Matrix, Vector},
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER,
    D3D11_REQ_CONSTANT_BUFFER_ELEMENT_COUNT,
    ID3D11Buffer,
};

use super::{
    Graphics,
    batch::create_buffer,
    device::{Device, DeviceCell},
};
use crate::{
    AsyncLoad,
    AsyncLoadTask,
    Dx,
    Error,
    GraphicsError,
    app::Inner,
    handle::{Handle, HandleType, Resource},
};

/// 1つの定数レジスターのバイト数。
const REGISTER_BYTE: usize = 16;
/// 定数バッファの大きさの上限。シェーダーが一度に参照できる大きさに当たる。
const MAX_BYTE: usize = D3D11_REQ_CONSTANT_BUFFER_ELEMENT_COUNT as usize * REGISTER_BYTE;

/// シェーダーに値を渡す定数バッファです。DxLibのシェーダー用定数バッファハンドルに当たります。
///
/// [`Dx::create_shader_constant_buffer`]で作り、[`Dx::set_shader_constant_buffer`]でシェーダーから使えるようにします。
/// 複製すると、同じバッファを共有します。すべての複製を破棄すると、バッファを解放します。
/// `DeleteShaderConstantBuffer`と`InitShaderConstantBuffer`に当たる関数はありません。
/// 使うように設定したバッファは、設定を変えるまで残ります。
#[derive(Clone)]
#[doc(alias = "DeleteShaderConstantBuffer")]
#[doc(alias = "InitShaderConstantBuffer")]
pub struct ShaderConstantBuffer(Handle<ConstantBufferResource>);

impl fmt::Debug for ShaderConstantBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShaderConstantBuffer")
            .finish_non_exhaustive()
    }
}

/// 定数バッファの資源。
pub(super) struct ConstantBufferResource {
    pub(super) buffer: DeviceCell<ID3D11Buffer>,
    /// 次に`buffer`へ送る内容。長さは`buffer`の大きさと等しい。
    data: RefCell<Box<[u8]>>,
}

impl Resource for ConstantBufferResource {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::ShaderConstantBuffer);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "大きさ {}バイト", self.data.borrow().len())
    }

    fn release_device(&self) {
        self.buffer.clear();
    }

    fn restore_device(&self, graphics: &Graphics) -> Result<(), Error> {
        let device = &graphics.device;
        let size = self.data.borrow().len();
        (self.buffer).set(create_buffer(
            device,
            size,
            D3D11_BIND_CONSTANT_BUFFER,
            false,
        )?);
        Ok(self.update(device)?)
    }
}

impl ConstantBufferResource {
    fn update(&self, device: &Device) -> Result<(), GraphicsError> {
        let buffer = self.buffer.get()?;
        let data = self.data.borrow();
        // SAFETY: バッファは、同じデバイスで`USAGE_DEFAULT`として作った。`data`は、バッファと同じ大きさで、
        // 呼び出しの間有効である。
        unsafe {
            device
                .context
                .UpdateSubresource(&buffer, 0, None, data.as_ptr().cast(), 0, 0);
        }
        Ok(())
    }
}

impl ShaderConstantBuffer {
    pub(super) fn get(&self, inner: &Inner) -> Result<&ConstantBufferResource, Error> {
        self.0.get(inner)
    }

    /// 所有者を確かめたバッファの資源を返す。
    pub(super) fn resource(&self) -> &ConstantBufferResource {
        self.0.resource()
    }
}

mod sealed {
    pub trait Sealed {}
}

/// [`Dx::write_shader_constant_buffer`]で書き込める値です。
///
/// 値は、すき間を入れずに並びます。[`bool`]は、HLSLと同じく4バイトの0か1になります。
pub trait ShaderConstant: sealed::Sealed {
    /// 書き込むバイト列を、`bytes`の後に加える。
    #[doc(hidden)]
    fn append_to(&self, bytes: &mut Vec<u8>);
}

macro_rules! impl_scalar {
    ($($ty:ty),*) => {$(
        impl sealed::Sealed for $ty {}
        impl ShaderConstant for $ty {
            fn append_to(&self, bytes: &mut Vec<u8>) {
                bytes.extend_from_slice(&self.to_le_bytes());
            }
        }
    )*};
}

impl_scalar!(f32, i32, u32);

/// 値を、同じ並びの配列として書き込む。
macro_rules! impl_as_array {
    ($($ty:ty: $value:ident => $array:expr),* $(,)?) => {$(
        impl sealed::Sealed for $ty {}
        impl ShaderConstant for $ty {
            fn append_to(&self, bytes: &mut Vec<u8>) {
                let $value = self;
                $array.append_to(bytes);
            }
        }
    )*};
}

impl_as_array! {
    bool: value => u32::from(*value),
    Float2: value => [value.u, value.v],
    Vector: value => [value.x, value.y, value.z],
    Float4: value => [value.x, value.y, value.z, value.w],
    ColorF: value => [value.r, value.g, value.b, value.a],
    Matrix: value => value.m,
}

impl<T: ShaderConstant> sealed::Sealed for [T] {}

impl<T: ShaderConstant> ShaderConstant for [T] {
    fn append_to(&self, bytes: &mut Vec<u8>) {
        for value in self {
            value.append_to(bytes);
        }
    }
}

impl<T: ShaderConstant, const N: usize> sealed::Sealed for [T; N] {}

impl<T: ShaderConstant, const N: usize> ShaderConstant for [T; N] {
    fn append_to(&self, bytes: &mut Vec<u8>) {
        self.as_slice().append_to(bytes);
    }
}

/// シェーダーに値を渡す定数バッファの関数です。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{ColorF, ShaderType};
///
/// // HLSLの次の宣言に当たるバッファを、ピクセルシェーダーに渡します。
/// // cbuffer Settings : register(b4) { float4 Color; float2 Offset; int Count; }
/// let settings = dx.create_shader_constant_buffer(32)?;
/// dx.write_shader_constant_buffer(&settings, 0, &ColorF::new(1.0, 0.5, 0.0, 1.0))?;
/// dx.write_shader_constant_buffer(&settings, 16, &[3.0_f32, 4.0])?;
/// dx.write_shader_constant_buffer(&settings, 24, &10_i32)?;
/// dx.update_shader_constant_buffer(&settings)?;
/// dx.set_shader_constant_buffer(Some(&settings), ShaderType::Pixel, 4)?;
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// `size`バイトの定数バッファを作ります。`CreateShaderConstantBuffer`に当たります。
    ///
    /// 最初の内容は、すべて0です。シェーダーの`cbuffer`より小さいと、足りない部分は0として読まれます。
    ///
    /// # Errors
    ///
    /// - `size`が、16から65536までの16の倍数でないとき: [`CoreError::InvalidArgument`]
    /// - 描画を使わない設定のときと、バッファを作れないとき: [`Error::Graphics`]
    pub fn create_shader_constant_buffer(
        &self,
        size: usize,
    ) -> Result<ShaderConstantBuffer, Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        if !(REGISTER_BYTE..=MAX_BYTE).contains(&size) || !size.is_multiple_of(REGISTER_BYTE) {
            let reason = "16から65536までの、16の倍数にしてください";
            return Err(CoreError::invalid_argument("size", reason).into());
        }
        let device = &graphics.device;
        let resource = ConstantBufferResource {
            buffer: create_buffer(device, size, D3D11_BIND_CONSTANT_BUFFER, false)?.into(),
            data: RefCell::new(vec![0; size].into()),
        };
        // 作った直後のバッファの内容は、決まっていない。
        resource.update(device)?;
        Ok(ShaderConstantBuffer(Handle::new(inner, resource)))
    }

    /// 定数バッファの`offset`バイト目から、`value`を書き込みます。
    /// `GetBufferShaderConstantBuffer`で得たアドレスに書き込むことに当たります。
    ///
    /// 書き込んだ値は、[`Dx::update_shader_constant_buffer`]を呼ぶまで、シェーダーには渡りません。
    ///
    /// 値は、すき間を入れずに並びます。HLSLは次のように並べるため、`offset`を合わせてください。
    ///
    /// - 16バイトの境目をまたぐ変数は、次の境目から始まります。
    /// - 配列の要素は、必ず16バイトの境目から始まります。[`f32`]や[`Vector`]の配列は、`float`や`float3`の配列とは並びが違います。
    ///   1つずつ書き込むか、[`Float4`]の配列にします。
    /// - 行列は、既定では列ごとに並びます。[`Matrix`]は行ごとに並ぶため、HLSLの宣言に`row_major`を付けます。付けないと、
    ///   行と列が入れ替わります。
    ///
    /// # Errors
    ///
    /// どの場合も、内容は変わりません。
    ///
    /// - `offset`が4の倍数でないときと、値がバッファからはみ出すとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]のバッファのとき: [`Error::HandleOwnerMismatch`]
    #[doc(alias = "GetBufferShaderConstantBuffer")]
    pub fn write_shader_constant_buffer<T: ShaderConstant + ?Sized>(
        &self,
        buffer: &ShaderConstantBuffer,
        offset: usize,
        value: &T,
    ) -> Result<(), Error> {
        let resource = buffer.get(self.enter())?;
        if !offset.is_multiple_of(4) {
            return Err(CoreError::invalid_argument("offset", "4の倍数にしてください").into());
        }
        let mut bytes = Vec::new();
        value.append_to(&mut bytes);
        let mut data = resource.data.borrow_mut();
        let dest = data
            .get_mut(offset..)
            .and_then(|data| data.get_mut(..bytes.len()))
            .ok_or(CoreError::invalid_argument(
                "offset",
                "値が、バッファの内側に収まる位置にしてください",
            ))?;
        dest.copy_from_slice(&bytes);
        Ok(())
    }

    /// 定数バッファに書き込んだ値を、シェーダーに渡します。`UpdateShaderConstantBuffer`に当たります。
    ///
    /// 先に描いたものの結果は変わりません。
    ///
    /// # Errors
    ///
    /// - 描画を使わない設定のとき: [`GraphicsError::Disabled`](crate::GraphicsError::Disabled)
    /// - 終了した[`Dx`]か別の[`Dx`]のバッファのとき: [`Error::HandleOwnerMismatch`]
    pub fn update_shader_constant_buffer(
        &self,
        buffer: &ShaderConstantBuffer,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let resource = buffer.get(inner)?;
        Ok(resource.update(&inner.graphics.get()?.device)?)
    }
}

impl AsyncLoad<'_> {
    /// [`Dx::create_shader_constant_buffer`]を、[`Dx::process_message`]の中で行います。
    pub fn create_shader_constant_buffer(
        &self,
        size: usize,
    ) -> AsyncLoadTask<ShaderConstantBuffer> {
        self.defer(move |dx| dx.create_shader_constant_buffer(size))
    }
}
