//! 頂点バッファと索引バッファの作成、更新と、それを使う描画。

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fmt,
    mem::offset_of,
    ops::{Bound, Range, RangeBounds},
};

use dxrust_core::{
    ColorU8,
    Error as CoreError,
    math::{Float4, Vector, VectorD},
};
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, E_OUTOFMEMORY},
        Graphics::{
            Direct3D::{
                D3D_PRIMITIVE_TOPOLOGY,
                D3D11_PRIMITIVE_TOPOLOGY_LINELIST,
                D3D11_PRIMITIVE_TOPOLOGY_LINESTRIP,
                D3D11_PRIMITIVE_TOPOLOGY_POINTLIST,
                D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
                D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
            },
            Direct3D11::{
                D3D11_BIND_FLAG,
                D3D11_BIND_INDEX_BUFFER,
                D3D11_BIND_VERTEX_BUFFER,
                D3D11_BOX,
                D3D11_INPUT_ELEMENT_DESC,
                D3D11_INPUT_PER_VERTEX_DATA,
                ID3D11Buffer,
                ID3D11InputLayout,
            },
            Dxgi::Common::{
                DXGI_FORMAT,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                DXGI_FORMAT_R16_UINT,
                DXGI_FORMAT_R32_UINT,
                DXGI_FORMAT_R32G32_FLOAT,
                DXGI_FORMAT_R32G32B32_FLOAT,
                DXGI_FORMAT_R32G32B32A32_FLOAT,
            },
        },
    },
    core::s,
};

use super::{
    Graph,
    Graphics,
    batch::{Geometry, Vertex, create_buffer},
    device::{Device, DeviceCell, FeatureLevel},
    model::ModelVertexLayout,
    polygon::{PrimitiveType, Vertex3d, check_finite},
    transform::to_f64,
    user_shader::ShaderDraw,
};
use crate::{
    Dx,
    Error,
    GraphicsError,
    app::Inner,
    error::{OsError, required},
    handle::{Handle, HandleType, Resource},
};

/// 一度にGPUへ送る要素の数。送るための一時的なメモリを、大きくしすぎないために分ける。
const UPLOAD_NUM: usize = 4096;

/// 索引バッファを調べた結果を残す数の上限。
const SCAN_CACHE_NUM: usize = 256;

/// 利用者のシェーダーに渡す、3D描画の頂点です。DxLibの`VERTEX3DSHADER`に当たります。
///
/// [`Dx::draw_primitive_3d_to_shader`]などに渡すか、[`Dx::create_vertex_buffer`]で作る頂点バッファに入れて、
/// 名前が`_to_shader_use_vertex_buffer`で終わる関数で描きます。
/// 値は、変換や検査をせずに頂点シェーダーへ渡します。頂点シェーダーでは、次の入力として読みます。
/// 使わない値は、宣言しなくてもかまいません。
///
/// ```hlsl
/// struct Input
/// {
///     float3 Position    : POSITION0; // position
///     float4 SubPosition : POSITION1; // sub_position
///     float3 Normal      : NORMAL0;   // normal
///     float3 Tangent     : TANGENT0;  // tangent
///     float3 Binormal    : BINORMAL0; // binormal
///     float4 Diffuse     : COLOR0;    // diffuse(赤、緑、青、アルファの順。0.0から1.0)
///     float4 Specular    : COLOR1;    // specular(同じ)
///     float2 TexCoords0  : TEXCOORD0; // uv
///     float2 TexCoords1  : TEXCOORD1; // sub_uv
/// };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[doc(alias = "VERTEX3DSHADER")]
pub struct Vertex3dShader {
    /// 座標。
    pub position: Vector,
    /// 補助の座標。
    pub sub_position: Float4,
    /// 法線。
    pub normal: Vector,
    /// 接線。
    pub tangent: Vector,
    /// 従法線。
    pub binormal: Vector,
    /// テクスチャの座標。
    pub uv: (f32, f32),
    /// 補助のテクスチャの座標。
    pub sub_uv: (f32, f32),
    /// 拡散反射光の色。
    pub diffuse: ColorU8,
    /// 鏡面反射光の色。
    pub specular: ColorU8,
}

/// GPUに送る[`Vertex3dShader`]の並び。
#[repr(C)]
struct ShaderVertexLayout {
    position: [f32; 3],
    sub_position: [f32; 4],
    normal: [f32; 3],
    tangent: [f32; 3],
    binormal: [f32; 3],
    diffuse: [u8; 4],
    specular: [u8; 4],
    uv: [f32; 2],
    sub_uv: [f32; 2],
}

/// GPUに送る[`Vertex2dShader`](super::Vertex2dShader)の並び。
#[repr(C)]
pub(super) struct ShaderVertex2dLayout {
    /// 画面の座標、Zバッファの値、視点からの奥行き。
    position: [f32; 4],
    diffuse: [u8; 4],
    specular: [u8; 4],
    uv: [f32; 2],
    sub_uv: [f32; 2],
}

/// 頂点シェーダーに渡す、頂点のデータの並び。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum VertexLayout {
    /// [`Vertex2d`](super::Vertex2d)。データは、[`VertexLayout::Vertex2dShader`]と同じように並べる。
    Vertex2d,
    /// [`Vertex2dShader`](super::Vertex2dShader)。
    Vertex2dShader,
    /// [`Vertex3d`]。データは、[`VertexLayout::Vertex3dShader`]と同じように並べる。
    Vertex3d,
    /// [`Vertex3dShader`]。
    Vertex3dShader,
    /// モデルの頂点。
    Model(ModelVertexLayout),
}

impl VertexLayout {
    /// `code`の頂点シェーダーにこの並びを渡すための、入力レイアウトを作る。
    pub(super) fn create(
        self,
        device: &Device,
        code: &[u8],
    ) -> Result<ID3D11InputLayout, GraphicsError> {
        const FLOAT2: DXGI_FORMAT = DXGI_FORMAT_R32G32_FLOAT;
        const FLOAT3: DXGI_FORMAT = DXGI_FORMAT_R32G32B32_FLOAT;
        const FLOAT4: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
        const COLOR: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

        let elements = match self {
            Self::Vertex2d | Self::Vertex2dShader => {
                type Layout = ShaderVertex2dLayout;
                let mut elements = vec![
                    (s!("POSITION"), 0, FLOAT4, offset_of!(Layout, position)),
                    (s!("COLOR"), 0, COLOR, offset_of!(Layout, diffuse)),
                    (s!("TEXCOORD"), 0, FLOAT2, offset_of!(Layout, uv)),
                ];
                if self == Self::Vertex2dShader {
                    elements.extend([
                        (s!("COLOR"), 1, COLOR, offset_of!(Layout, specular)),
                        (s!("TEXCOORD"), 1, FLOAT2, offset_of!(Layout, sub_uv)),
                    ]);
                }
                elements
            }
            Self::Vertex3d | Self::Vertex3dShader => {
                type Layout = ShaderVertexLayout;
                let mut elements = vec![
                    (s!("POSITION"), 0, FLOAT3, offset_of!(Layout, position)),
                    (s!("NORMAL"), 0, FLOAT3, offset_of!(Layout, normal)),
                    (s!("COLOR"), 0, COLOR, offset_of!(Layout, diffuse)),
                    (s!("COLOR"), 1, COLOR, offset_of!(Layout, specular)),
                    (s!("TEXCOORD"), 0, FLOAT2, offset_of!(Layout, uv)),
                    (s!("TEXCOORD"), 1, FLOAT2, offset_of!(Layout, sub_uv)),
                ];
                if self == Self::Vertex3dShader {
                    elements.extend([
                        (s!("POSITION"), 1, FLOAT4, offset_of!(Layout, sub_position)),
                        (s!("TANGENT"), 0, FLOAT3, offset_of!(Layout, tangent)),
                        (s!("BINORMAL"), 0, FLOAT3, offset_of!(Layout, binormal)),
                    ]);
                }
                elements
            }
            Self::Model(layout) => layout.elements(),
        };
        let elements: Vec<_> = (elements.into_iter())
            .map(|(name, index, format, offset)| D3D11_INPUT_ELEMENT_DESC {
                SemanticName: name,
                SemanticIndex: index,
                Format: format,
                AlignedByteOffset: offset as u32,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                ..Default::default()
            })
            .collect();
        let mut layout = None;
        // SAFETY: 設定の構造体と、それが指すデータは、呼び出しの間有効である。`code`は、`CreateVertexShader`が
        // 受け付けたデータである。シェーダーの入力と合うかは、Direct3D 11が検査する。
        let result = unsafe {
            device
                .device
                .CreateInputLayout(&elements, code, Some(&mut layout))
        };
        match result {
            Ok(()) => Ok(required(layout, "CreateInputLayout")?),
            Err(error) if error.code() == E_INVALIDARG => Err(GraphicsError::VertexLayoutMismatch),
            Err(error) => Err(OsError::new("CreateInputLayout", error.code()).into()),
        }
    }
}

mod sealed {
    use super::{CoreError, D3D11_BIND_FLAG, HandleType};

    /// バッファに入れる値。クレートの外からは、名前を参照できず、実装もできない。項目は内部用で、互換性を保証しない。
    pub trait Element: Copy + 'static {
        /// バッファを作った直後の値。
        const ZERO: Self;
        /// GPUに送るときの、1つの値のバイト数。
        const BYTE: usize;
        const BIND: D3D11_BIND_FLAG;
        const HANDLE_TYPE: HandleType;
        /// ログに出す、値の名前。
        const NAME: &'static str;

        /// バッファに入れてよい値かを確かめる。
        fn check(&self) -> Result<(), CoreError>;

        /// GPUに送るバイト列を、`bytes`の後に加える。
        fn append_to(&self, bytes: &mut Vec<u8>);
    }
}

use sealed::Element;

/// [`VertexBuffer`]に入れられる頂点です。[`Vertex3d`]と[`Vertex3dShader`]が実装しています。
///
/// ほかの型には実装できません。項目は内部用で、互換性を保証しません。
pub trait BufferVertex: Element {
    #[doc(hidden)]
    fn position(&self) -> Vector;
}

impl Element for Vertex3d {
    const ZERO: Self = Self {
        position: Vector::new(0.0, 0.0, 0.0),
        normal: Vector::new(0.0, 0.0, 0.0),
        uv: (0.0, 0.0),
        diffuse: ColorU8::new(0, 0, 0, 0),
        specular: ColorU8::new(0, 0, 0, 0),
    };
    const BYTE: usize = size_of::<Vertex>();
    const BIND: D3D11_BIND_FLAG = D3D11_BIND_VERTEX_BUFFER;
    const HANDLE_TYPE: HandleType = HandleType::VertexBuffer;
    const NAME: &'static str = "Vertex3d";

    fn check(&self) -> Result<(), CoreError> {
        let Vector { x, y, z } = self.position;
        let Vector {
            x: normal_x,
            y: normal_y,
            z: normal_z,
        } = self.normal;
        let (u, v) = self.uv;
        check_finite("vertices", [x, y, z, normal_x, normal_y, normal_z, u, v])
    }

    fn append_to(&self, bytes: &mut Vec<u8>) {
        let Vector { x, y, z } = self.position;
        // 長さによる誤差が出ないように、`f64`で長さを1にする。長さが0なら、0のままにする。
        let normal = to_f64(self.normal)
            .normalize()
            .unwrap_or(VectorD::new(0.0, 0.0, 0.0));
        Vertex::append_to(
            [x, y, z, 1.0],
            [normal.x, normal.y, normal.z].map(|value| value as f32),
            self.uv.into(),
            self.diffuse,
            self.specular,
            bytes,
        );
    }
}

impl BufferVertex for Vertex3d {
    fn position(&self) -> Vector {
        self.position
    }
}

impl Vertex3dShader {
    /// GPUに送るときの、1つの頂点のバイト数。
    pub(super) const LAYOUT_BYTE: usize = size_of::<ShaderVertexLayout>();

    /// GPUに送るバイト列を、`bytes`の後に加える。
    pub(super) fn append_layout_to(&self, bytes: &mut Vec<u8>) {
        let mut floats = |values: &[f32]| {
            bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
        };
        let Float4 { x, y, z, w } = self.sub_position;
        // `ShaderVertexLayout`の順に並べる。
        floats(&[self.position.x, self.position.y, self.position.z]);
        floats(&[x, y, z, w]);
        for Vector { x, y, z } in [self.normal, self.tangent, self.binormal] {
            floats(&[x, y, z]);
        }
        for ColorU8 { r, g, b, a } in [self.diffuse, self.specular] {
            bytes.extend([r, g, b, a]);
        }
        for (u, v) in [self.uv, self.sub_uv] {
            bytes.extend([u, v].iter().flat_map(|value| value.to_le_bytes()));
        }
    }
}

impl Element for Vertex3dShader {
    const ZERO: Self = Self {
        position: Vector::new(0.0, 0.0, 0.0),
        sub_position: Float4::new(0.0, 0.0, 0.0, 0.0),
        normal: Vector::new(0.0, 0.0, 0.0),
        tangent: Vector::new(0.0, 0.0, 0.0),
        binormal: Vector::new(0.0, 0.0, 0.0),
        uv: (0.0, 0.0),
        sub_uv: (0.0, 0.0),
        diffuse: ColorU8::new(0, 0, 0, 0),
        specular: ColorU8::new(0, 0, 0, 0),
    };
    const BYTE: usize = Self::LAYOUT_BYTE;
    const BIND: D3D11_BIND_FLAG = D3D11_BIND_VERTEX_BUFFER;
    const HANDLE_TYPE: HandleType = HandleType::VertexBuffer;
    const NAME: &'static str = "Vertex3dShader";

    fn check(&self) -> Result<(), CoreError> {
        Ok(())
    }

    fn append_to(&self, bytes: &mut Vec<u8>) {
        self.append_layout_to(bytes);
    }
}

impl BufferVertex for Vertex3dShader {
    fn position(&self) -> Vector {
        self.position
    }
}

/// [`IndexBuffer`]に入れられる番号です。[`u16`]と[`u32`]が実装しています。
///
/// DxLibの`DX_INDEX_TYPE_…`に当たります。ほかの型には実装できません。項目は内部用で、互換性を保証しません。
#[doc(alias = "DX_INDEX_TYPE_16BIT")]
#[doc(alias = "DX_INDEX_TYPE_32BIT")]
pub trait BufferIndex: Element + Into<u32> {
    #[doc(hidden)]
    const FORMAT: DXGI_FORMAT;
    /// 続けて描く図形を、そこで切る番号。
    #[doc(hidden)]
    const CUT: u32;
}

macro_rules! impl_index {
    ($ty:ty, $format:expr) => {
        impl Element for $ty {
            const ZERO: Self = 0;
            const BYTE: usize = size_of::<Self>();
            const BIND: D3D11_BIND_FLAG = D3D11_BIND_INDEX_BUFFER;
            const HANDLE_TYPE: HandleType = HandleType::IndexBuffer;
            const NAME: &'static str = stringify!($ty);

            fn check(&self) -> Result<(), CoreError> {
                Ok(())
            }

            fn append_to(&self, bytes: &mut Vec<u8>) {
                bytes.extend(self.to_le_bytes());
            }
        }

        impl BufferIndex for $ty {
            const FORMAT: DXGI_FORMAT = $format;
            const CUT: u32 = <$ty>::MAX as u32;
        }
    };
}

impl_index!(u16, DXGI_FORMAT_R16_UINT);
impl_index!(u32, DXGI_FORMAT_R32_UINT);

/// 頂点を、あらかじめGPUに送っておくバッファです。DxLibの頂点バッファハンドルに当たります。
///
/// [`Dx::create_vertex_buffer`]で作ります。`V`は頂点の型で、[`Vertex3d`]か[`Vertex3dShader`]です。
/// 複製すると、同じバッファを共有します。すべての複製を破棄すると、バッファを解放します。
/// `DeleteVertexBuffer`と`InitVertexBuffer`に当たる関数はありません。
#[doc(alias = "DeleteVertexBuffer")]
#[doc(alias = "InitVertexBuffer")]
pub struct VertexBuffer<V: BufferVertex>(Handle<BufferResource<V>>);

/// 使う頂点の番号を、あらかじめGPUに送っておくバッファです。DxLibのインデックスバッファハンドルに当たります。
///
/// [`Dx::create_index_buffer`]で作ります。`I`は番号の型で、[`u16`]か[`u32`]です。
/// 複製すると、同じバッファを共有します。すべての複製を破棄すると、バッファを解放します。
/// `DeleteIndexBuffer`と`InitIndexBuffer`に当たる関数はありません。
#[doc(alias = "DeleteIndexBuffer")]
#[doc(alias = "InitIndexBuffer")]
pub struct IndexBuffer<I: BufferIndex>(Handle<BufferResource<I>>);

macro_rules! impl_handle {
    ($name:ident, $bound:ident) => {
        impl<T: $bound> Clone for $name<T> {
            fn clone(&self) -> Self {
                Self(self.0.clone())
            }
        }

        impl<T: $bound> fmt::Debug for $name<T> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        }
    };
}

impl_handle!(VertexBuffer, BufferVertex);
impl_handle!(IndexBuffer, BufferIndex);

/// 頂点バッファと索引バッファの資源。
struct BufferResource<T> {
    buffer: DeviceCell<ID3D11Buffer>,
    /// `buffer`と同じ内容。長さは変わらない。
    data: RefCell<Vec<T>>,
    /// `data`の頂点の座標の、絶対値の最大。調べていなければ`None`。
    extent: Cell<Option<f32>>,
    /// `data`の番号の範囲と、続けて描く図形かどうかごとの、調べた結果。
    scans: RefCell<HashMap<(Range<usize>, bool), IndexScan>>,
}

impl<T: Element> Resource for BufferResource<T> {
    const HANDLE_TYPE: Option<HandleType> = Some(T::HANDLE_TYPE);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}個", T::NAME, self.len())
    }

    fn release_device(&self) {
        self.buffer.clear();
    }

    fn restore_device(&self, graphics: &Graphics) -> Result<(), Error> {
        let device = &graphics.device;
        let data = self.data.borrow();
        let buffer = create_buffer(device, data.len() * T::BYTE, T::BIND, false)?;
        upload(device, &buffer, 0, &data);
        self.buffer.set(buffer);
        Ok(())
    }
}

impl<T: Element> BufferResource<T> {
    /// `T::ZERO`が`num`個並んだバッファを作る。`max_num`は、`num`の上限。
    fn new(device: &Device, num: usize, max_num: u64) -> Result<Self, Error> {
        let bytes = (num.checked_mul(T::BYTE))
            .filter(|&bytes| bytes > 0 && u32::try_from(bytes).is_ok() && num as u64 <= max_num)
            .ok_or(CoreError::invalid_argument(
                "num",
                "1以上で、GPUが扱える数にしてください",
            ))?;
        // 大きすぎる数を先に断るために、GPUのバッファから作る。
        let buffer = create_buffer(device, bytes, T::BIND, false)?;
        let mut data = Vec::new();
        data.try_reserve_exact(num)
            .map_err(|_| GraphicsError::from(OsError::new("CreateBuffer", E_OUTOFMEMORY)))?;
        data.resize(num, T::ZERO);
        upload(device, &buffer, 0, &data);
        Ok(Self {
            buffer: buffer.into(),
            data: RefCell::new(data),
            extent: Cell::new(None),
            scans: RefCell::default(),
        })
    }

    /// 値の数。
    fn len(&self) -> usize {
        self.data.borrow().len()
    }

    /// `start`番目から、`values`に替える。範囲は、呼び出し側が確かめる。
    fn set(&self, device: &Device, start: usize, values: &[T]) -> Result<(), GraphicsError> {
        let buffer = self.buffer.get()?;
        self.data.borrow_mut()[start..][..values.len()].copy_from_slice(values);
        self.extent.take();
        self.scans.borrow_mut().clear();
        upload(device, &buffer, start, values);
        Ok(())
    }
}

/// `values`を、`buffer`の`start`番目から書き込む。`buffer`は、`values`が収まる大きさでなければならない。
fn upload<T: Element>(device: &Device, buffer: &ID3D11Buffer, start: usize, values: &[T]) {
    let mut bytes = Vec::with_capacity(values.len().min(UPLOAD_NUM) * T::BYTE);
    let mut left = start * T::BYTE;
    for values in values.chunks(UPLOAD_NUM) {
        bytes.clear();
        for value in values {
            value.append_to(&mut bytes);
        }
        let right = left + bytes.len();
        let area = D3D11_BOX {
            left: left as u32,
            top: 0,
            front: 0,
            right: right as u32,
            bottom: 1,
            back: 1,
        };
        // SAFETY: バッファは、同じデバイスで`USAGE_DEFAULT`として作った。`area`はバッファに収まり、
        // `bytes`は`area`と同じ大きさで、呼び出しの間有効である。
        unsafe {
            let data = bytes.as_ptr().cast();
            (device.context).UpdateSubresource(buffer, 0, Some(&area), data, 0, 0);
        }
        left = right;
    }
}

/// `range`が`len`個の中に収まるかを確かめて、始めと終わりの位置にする。
fn check_range(
    name: &'static str,
    range: &impl RangeBounds<usize>,
    len: usize,
) -> Result<Range<usize>, CoreError> {
    let start = match range.start_bound() {
        Bound::Included(&start) => Some(start),
        Bound::Excluded(&start) => start.checked_add(1),
        Bound::Unbounded => Some(0),
    };
    let end = match range.end_bound() {
        Bound::Included(&end) => end.checked_add(1),
        Bound::Excluded(&end) => Some(end),
        Bound::Unbounded => Some(len),
    };
    match (start, end) {
        (Some(start), Some(end)) if start <= end && end <= len => Ok(start..end),
        _ => Err(CoreError::invalid_argument(
            name,
            "バッファの内側に収まる範囲にしてください",
        )),
    }
}

impl Dx {
    /// `resource`の`start`番目から、`values`に替える。
    fn set_buffer_data<T: Element>(
        &self,
        resource: &BufferResource<T>,
        start: usize,
        values: &[T],
    ) -> Result<(), Error> {
        let graphics = self.enter().graphics.get()?;
        let len = resource.len();
        let fits = start
            .checked_add(values.len())
            .is_some_and(|end| end <= len);
        if !fits {
            return Err(CoreError::invalid_argument(
                "set_index",
                "データが、バッファの内側に収まる位置にしてください",
            )
            .into());
        }
        values.iter().try_for_each(Element::check)?;
        Ok(resource.set(&graphics.device, start, values)?)
    }

    /// `resource`の`range`を`f`で書き換える。
    fn update_buffer<T: Element, R>(
        &self,
        resource: &BufferResource<T>,
        range: impl RangeBounds<usize>,
        f: impl FnOnce(&mut [T]) -> R,
    ) -> Result<R, Error> {
        self.enter().graphics.get()?;
        // `range`と`f`の処理が同じバッファを使えるように、借用を残さず、複製を書き換えさせる。
        let range = check_range("range", &range, resource.len())?;
        let mut values = resource.data.borrow()[range.clone()].to_vec();
        let result = f(&mut values);
        self.set_buffer_data(resource, range.start, &values)?;
        Ok(result)
    }
}

/// 頂点の番号と図形の数の上限。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Limits {
    pub(super) max_vertex_index: u32,
    max_primitive_count: u32,
}

impl Limits {
    /// Direct3D 11の仕様で決まっている値。
    pub(super) fn new(level: FeatureLevel) -> Self {
        use FeatureLevel::*;
        let (max_vertex_index, max_primitive_count) = match level {
            Level9_1 => (65534, 65535),
            Level9_2 | Level9_3 => (1_048_575, 1_048_575),
            Level10_0 | Level10_1 | Level11_0 | Level11_1 => (u32::MAX, u32::MAX),
        };
        Self {
            max_vertex_index,
            max_primitive_count,
        }
    }

    /// `num`個の頂点か番号で、`primitive_type`の図形を描けるかを確かめる。
    pub(super) fn check(
        self,
        name: &'static str,
        primitive_type: PrimitiveType,
        num: usize,
    ) -> Result<(), CoreError> {
        if !primitive_type.accepts(num) {
            return Err(CoreError::invalid_argument(
                name,
                "図形を作れる数にしてください",
            ));
        }
        if primitive_count(primitive_type, num) as u64 > u64::from(self.max_primitive_count) {
            return Err(CoreError::invalid_argument(
                name,
                "図形の数を、max_primitive_countの値以下にしてください",
            ));
        }
        Ok(())
    }
}

/// `num`個の頂点で描く図形の数。
fn primitive_count(primitive_type: PrimitiveType, num: usize) -> usize {
    match primitive_type {
        PrimitiveType::PointList => num,
        PrimitiveType::LineList => num / 2,
        PrimitiveType::LineStrip => num.saturating_sub(1),
        PrimitiveType::TriangleList => num / 3,
        PrimitiveType::TriangleStrip | PrimitiveType::TriangleFan => num.saturating_sub(2),
    }
}

/// Direct3D 11での図形の作り方。Direct3D 11にない種類なら`None`。
pub(super) fn primitive_topology(primitive_type: PrimitiveType) -> Option<D3D_PRIMITIVE_TOPOLOGY> {
    match primitive_type {
        PrimitiveType::PointList => Some(D3D11_PRIMITIVE_TOPOLOGY_POINTLIST),
        PrimitiveType::LineList => Some(D3D11_PRIMITIVE_TOPOLOGY_LINELIST),
        PrimitiveType::LineStrip => Some(D3D11_PRIMITIVE_TOPOLOGY_LINESTRIP),
        PrimitiveType::TriangleList => Some(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST),
        PrimitiveType::TriangleStrip => Some(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP),
        PrimitiveType::TriangleFan => None,
    }
}

/// 続けて描く種類のうち、番号で図形を切れるものか。
pub(super) fn is_strip(primitive_type: PrimitiveType) -> bool {
    matches!(
        primitive_type,
        PrimitiveType::LineStrip | PrimitiveType::TriangleStrip
    )
}

/// 番号の並びを調べた結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct IndexScan {
    /// 図形を切る番号を除いた、番号の最小と最大。番号がなければ`None`。
    pub(super) min_max: Option<(u32, u32)>,
    /// 図形を切る番号があるか。
    has_cut: bool,
}

impl IndexScan {
    /// `cut`は、図形を切る番号。切らない種類の図形なら`None`。
    pub(super) fn new(indices: impl IntoIterator<Item = u32>, cut: Option<u32>) -> Self {
        let mut scan = Self {
            min_max: None,
            has_cut: false,
        };
        for index in indices {
            if Some(index) == cut {
                scan.has_cut = true;
            } else {
                let (min, max) = scan.min_max.unwrap_or((index, index));
                scan.min_max = Some((min.min(index), max.max(index)));
            }
        }
        scan
    }
}

impl<I: BufferIndex> BufferResource<I> {
    /// `range`の番号を調べる。`strip`なら、続けて描く図形として調べる。
    fn scan(&self, range: Range<usize>, strip: bool) -> IndexScan {
        let mut scans = self.scans.borrow_mut();
        let key = (range.clone(), strip);
        if let Some(scan) = scans.get(&key) {
            return *scan;
        }
        if scans.len() >= SCAN_CACHE_NUM {
            scans.clear();
        }
        let indices = &self.data.borrow()[range];
        let scan = IndexScan::new(
            indices.iter().map(|&index| index.into()),
            strip.then_some(I::CUT),
        );
        scans.insert(key, scan);
        scan
    }
}

/// 座標の絶対値の最大。有限でない値があれば無限大。
pub(super) fn position_extent(positions: impl IntoIterator<Item = Vector>) -> f32 {
    (positions.into_iter())
        .flat_map(|Vector { x, y, z }| [x, y, z])
        .fold(0.0, |extent, value| {
            if value.is_finite() {
                value.abs().max(extent)
            } else {
                f32::INFINITY
            }
        })
}

impl<V: BufferVertex> BufferResource<V> {
    /// 頂点の座標の絶対値の最大。有限でない値があれば無限大。
    fn extent(&self) -> f32 {
        let extent = (self.extent.get())
            .unwrap_or_else(|| position_extent(self.data.borrow().iter().map(V::position)));
        self.extent.set(Some(extent));
        extent
    }
}

/// `num`個の頂点を、`PrimitiveType::order`の順の番号に直しても、GPUのバッファに入るかを確かめる。
///
/// 続けて描く種類のうち、番号に直すのは`TriangleFan`だけなので、ほかの種類では番号が増えないとみなす。
pub(super) fn check_order_size(
    name: &'static str,
    primitive_type: PrimitiveType,
    num: usize,
) -> Result<(), CoreError> {
    let indices = if primitive_type == PrimitiveType::TriangleFan {
        primitive_count(primitive_type, num) as u64 * 3
    } else {
        num as u64
    };
    if indices * size_of::<u32>() as u64 > u64::from(u32::MAX) {
        return Err(CoreError::invalid_argument(
            name,
            "GPUに送る番号が、4GiBより小さくなる数にしてください",
        ));
    }
    Ok(())
}

/// `scan`の番号で描ける機能レベルかを確かめる。
pub(super) fn check_index_level(
    level: FeatureLevel,
    primitive_type: PrimitiveType,
    scan: IndexScan,
) -> Result<(), GraphicsError> {
    // 機能レベル10.0未満では、点は番号で指定できず、図形を切ることもできない。
    let required = FeatureLevel::Level10_0;
    let draws_points = primitive_type == PrimitiveType::PointList && scan.min_max.is_some();
    if (draws_points || scan.has_cut) && level < required {
        return Err(GraphicsError::UnsupportedFeatureLevel { required });
    }
    Ok(())
}

/// `indices`を入れた、1回だけ使う索引バッファを作る。
pub(super) fn create_indices(
    device: &Device,
    indices: &[u32],
) -> Result<(ID3D11Buffer, DXGI_FORMAT), GraphicsError> {
    fn create<I: BufferIndex>(
        device: &Device,
        indices: &[I],
    ) -> Result<(ID3D11Buffer, DXGI_FORMAT), GraphicsError> {
        let buffer = create_buffer(device, size_of_val(indices), I::BIND, false)?;
        upload(device, &buffer, 0, indices);
        Ok((buffer, I::FORMAT))
    }
    // 機能レベル9.1でも使えるように、できるだけ16ビットにする。図形を切る番号は、頂点の番号として使えない。
    let small: Option<Vec<u16>> = indices
        .iter()
        .map(|&index| index.try_into().ok().filter(|&index| index != u16::MAX))
        .collect();
    match small {
        Some(indices) => create(device, &indices),
        None => create(device, indices),
    }
}

/// 頂点バッファの`range`の頂点を、順に使う並びを作る。描くものがなければ`None`。
fn vertex_geometry<V: BufferVertex>(
    device: &Device,
    vertices: &BufferResource<V>,
    primitive_type: PrimitiveType,
    range: &impl RangeBounds<usize>,
) -> Result<Option<Geometry>, Error> {
    let range = check_range("range", range, vertices.len())?;
    let num = range.len();
    Limits::new(device.feature_level).check("range", primitive_type, num)?;
    if num == 0 {
        return Ok(None);
    }
    let mut geometry = Geometry {
        skin: None,
        vertices: Some((vertices.buffer.get()?, V::BYTE as u32)),
        indices: None,
        primitive_topology: D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
        topology: primitive_type.topology(),
        num: num as u32,
        start: range.start as u32,
        base_vertex: 0,
    };
    if let Some(topology) = primitive_topology(primitive_type) {
        geometry.primitive_topology = topology;
    } else {
        // Direct3D 11にない種類は、三角形ごとの番号で描く。
        check_order_size("range", primitive_type, num)?;
        let order = primitive_type.order(num);
        let indices: Vec<_> = order.iter().map(|i| (range.start + i) as u32).collect();
        geometry.indices = Some(create_indices(device, &indices)?);
        geometry.num = indices.len() as u32;
        geometry.start = 0;
    }
    Ok(Some(geometry))
}

/// 索引バッファの`range`の番号に`base_vertex`を足した頂点を、順に使う並びを作る。描くものがなければ`None`。
fn indexed_geometry<V: BufferVertex, I: BufferIndex>(
    device: &Device,
    (vertices, indices): (&BufferResource<V>, &BufferResource<I>),
    primitive_type: PrimitiveType,
    base_vertex: i32,
    range: &impl RangeBounds<usize>,
) -> Result<Option<Geometry>, Error> {
    let range = check_range("range", range, indices.len())?;
    let num = range.len();
    Limits::new(device.feature_level).check("range", primitive_type, num)?;
    let strip = is_strip(primitive_type);
    let scan = indices.scan(range.clone(), strip);
    let vertex_num = vertices.len() as i64;
    let base = i64::from(base_vertex);
    if let Some((min, max)) = scan.min_max
        && !(i64::from(min) + base >= 0 && i64::from(max) + base < vertex_num)
    {
        return Err(CoreError::invalid_argument(
            "base_vertex",
            "索引バッファの番号に足すと、頂点バッファの内側の番号になる値にしてください",
        )
        .into());
    }
    check_index_level(device.feature_level, primitive_type, scan)?;
    let Some((_, max)) = scan.min_max else {
        return Ok(None);
    };
    let mut geometry = Geometry {
        skin: None,
        vertices: Some((vertices.buffer.get()?, V::BYTE as u32)),
        indices: Some((indices.buffer.get()?, I::FORMAT)),
        primitive_topology: D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
        topology: primitive_type.topology(),
        num: num as u32,
        start: range.start as u32,
        base_vertex,
    };
    let topology = primitive_topology(primitive_type);
    if let Some(topology) = topology {
        geometry.primitive_topology = topology;
    }
    // 図形を切る番号は、続けて描かない種類でも、頂点の番号として使えない。32ビットでは、頂点がこの番号に届かない。
    if topology.is_none() || max == I::CUT {
        check_order_size("range", primitive_type, num)?;
        let source = &indices.data.borrow()[range];
        let order = primitive_type.order(num);
        let indices: Vec<_> = order
            .iter()
            // 足した結果が頂点の数より小さいことは、上で確かめた。
            .map(|&i| (i64::from(source[i].into()) + base) as u32)
            .collect();
        geometry.indices = Some(create_indices(device, &indices)?);
        geometry.num = indices.len() as u32;
        geometry.start = 0;
        geometry.base_vertex = 0;
    }
    Ok(Some(geometry))
}

impl Inner {
    /// `vertices`の頂点を使う`geometry`を、利用者のシェーダーで描く。
    fn draw_shader_geometry(
        &self,
        geometry: Option<&Geometry>,
        vertices: &BufferResource<Vertex3dShader>,
    ) -> Result<(), Error> {
        let Some(geometry) = geometry else {
            return Ok(());
        };
        let draw = ShaderDraw {
            geometry,
            layout: Some(VertexLayout::Vertex3dShader),
            texture: None,
        };
        self.draw_with_user_shader(&draw, true, ("vertex_buffer", &|| vertices.extent()))
    }
}

/// 頂点バッファと索引バッファの作成と更新の関数です。
///
/// 頂点を何度も描くときは、頂点バッファに入れておくと、描くたびにGPUへ送らずに済みます。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx, graph: &dxrust::Graph) -> Result<(), dxrust::Error> {
/// use dxrust::{ColorU8, Vector, Vertex3d};
///
/// let white = ColorU8::new(255, 255, 255, 255);
/// let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
/// let vertices = corners.map(|(u, v)| Vertex3d {
///     position: Vector::new(u * 100.0, 100.0 - v * 100.0, 0.0),
///     normal: Vector::new(0.0, 0.0, -1.0),
///     uv: (u, v),
///     diffuse: white,
///     specular: ColorU8::new(0, 0, 0, 0),
/// });
/// let vertex_buffer = dx.create_vertex_buffer(vertices.len())?;
/// dx.set_vertex_buffer_data(0, &vertices, &vertex_buffer)?;
/// let index_buffer = dx.create_index_buffer::<u16>(6)?;
/// dx.set_index_buffer_data(0, &[0, 1, 2, 2, 1, 3], &index_buffer)?;
///
/// dx.draw_polygon_indexed_3d_use_vertex_buffer(&vertex_buffer, &index_buffer, Some(graph), true)?;
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// `num`個の頂点が入る頂点バッファを作ります。`CreateVertexBuffer`に当たります。
    ///
    /// 頂点の型は、`dx.create_vertex_buffer::<Vertex3d>(100)`のように選びます。[`Vertex3d`]は`DX_VERTEX_TYPE_NORMAL_3D`、
    /// [`Vertex3dShader`]は`DX_VERTEX_TYPE_SHADER_3D`に当たります。
    /// 最初の内容は、座標や色などがすべて0の頂点です。
    ///
    /// # Errors
    ///
    /// - `num`が0のとき、GPUに送る大きさが4GiB以上になるとき、[`Dx::max_vertex_index`]に1を足した数より大きいとき:
    ///   [`CoreError::InvalidArgument`]
    /// - 描画を使わない設定のときと、メモリが足りないなどの理由でバッファを作れないとき: [`Error::Graphics`]
    #[doc(alias = "DX_VERTEX_TYPE_NORMAL_3D")]
    #[doc(alias = "DX_VERTEX_TYPE_SHADER_3D")]
    pub fn create_vertex_buffer<V: BufferVertex>(
        &self,
        num: usize,
    ) -> Result<VertexBuffer<V>, Error> {
        let inner = self.enter();
        let device = &inner.graphics.get()?.device;
        let max_num = u64::from(Limits::new(device.feature_level).max_vertex_index) + 1;
        let resource = BufferResource::new(device, num, max_num)?;
        Ok(VertexBuffer(Handle::new(inner, resource)))
    }

    /// 頂点バッファの`set_index`番目から、`vertices`に替えます。`SetVertexBufferData`に当たります。
    ///
    /// 先に描いたものの結果は変わりません。`vertices`が空なら、何も変えません。
    ///
    /// # Errors
    ///
    /// どの場合も、内容は変わりません。
    ///
    /// - `vertices`がバッファからはみ出すとき: [`CoreError::InvalidArgument`]
    /// - [`Vertex3d`]の座標、法線、画像の座標が、無限大か非数のとき: [`CoreError::InvalidArgument`]
    /// - 描画を使わない設定のとき: [`GraphicsError::Disabled`]
    /// - 終了した[`Dx`]か別の[`Dx`]のバッファのとき: [`Error::HandleOwnerMismatch`]
    pub fn set_vertex_buffer_data<V: BufferVertex>(
        &self,
        set_index: usize,
        vertices: &[V],
        vertex_buffer: &VertexBuffer<V>,
    ) -> Result<(), Error> {
        let resource = vertex_buffer.0.get(self.enter())?;
        self.set_buffer_data(resource, set_index, vertices)
    }

    /// 頂点バッファの`range`の頂点を、`f`で読み書きし、GPUに送ります。`f`の戻り値を返します。
    /// `GetBufferVertexBuffer`で得たアドレスに書き込み、`UpdateVertexBuffer`を呼ぶことに当たります。
    ///
    /// `f`には、`range`の頂点の複製を渡します。`f`の中で同じバッファの同じ範囲を変えても、`f`の結果に替わります。
    ///
    /// ```no_run
    /// # fn example(
    /// #     dx: &dxrust::Dx,
    /// #     vertex_buffer: &dxrust::VertexBuffer<dxrust::Vertex3d>,
    /// # ) -> Result<(), dxrust::Error> {
    /// dx.update_vertex_buffer(vertex_buffer, 4..8, |vertices| {
    ///     for vertex in vertices {
    ///         vertex.position.y += 10.0;
    ///     }
    /// })?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// どの場合も、内容は変わりません。`f`を呼ぶのは、書き換えた頂点を使えないときだけです。
    ///
    /// - `range`がバッファからはみ出すときと、始めが終わりより後のとき: [`CoreError::InvalidArgument`]
    /// - 書き換えた[`Vertex3d`]の座標、法線、画像の座標が、無限大か非数のとき: [`CoreError::InvalidArgument`]
    /// - 描画を使わない設定のとき: [`GraphicsError::Disabled`]
    /// - 終了した[`Dx`]か別の[`Dx`]のバッファのとき: [`Error::HandleOwnerMismatch`]
    #[doc(alias = "GetBufferVertexBuffer")]
    pub fn update_vertex_buffer<V: BufferVertex, R>(
        &self,
        vertex_buffer: &VertexBuffer<V>,
        range: impl RangeBounds<usize>,
        f: impl FnOnce(&mut [V]) -> R,
    ) -> Result<R, Error> {
        let resource = vertex_buffer.0.get(self.enter())?;
        self.update_buffer(resource, range, f)
    }

    /// `num`個の番号が入る索引バッファを作ります。`CreateIndexBuffer`に当たります。
    ///
    /// 番号の型は、`dx.create_index_buffer::<u16>(100)`のように選びます。最初の内容は、すべて0です。
    ///
    /// # Errors
    ///
    /// - `num`が0のときと、GPUに送る大きさが4GiB以上になるとき: [`CoreError::InvalidArgument`]
    /// - 番号の型が[`u32`]で、デバイスの機能レベルが9.1のとき: [`GraphicsError::UnsupportedFeatureLevel`]
    /// - 描画を使わない設定のときと、メモリが足りないなどの理由でバッファを作れないとき: [`Error::Graphics`]
    pub fn create_index_buffer<I: BufferIndex>(&self, num: usize) -> Result<IndexBuffer<I>, Error> {
        let inner = self.enter();
        let device = &inner.graphics.get()?.device;
        check_index_format(device.feature_level, I::FORMAT)?;
        let resource = BufferResource::new(device, num, u64::MAX)?;
        Ok(IndexBuffer(Handle::new(inner, resource)))
    }

    /// 索引バッファの`set_index`番目から、`indices`に替えます。`SetIndexBufferData`に当たります。
    ///
    /// 先に描いたものの結果は変わりません。`indices`が空なら、何も変えません。
    /// 番号が頂点の数より小さいかは、描くときに調べます。
    ///
    /// # Errors
    ///
    /// どの場合も、内容は変わりません。
    ///
    /// - `indices`がバッファからはみ出すとき: [`CoreError::InvalidArgument`]
    /// - 描画を使わない設定のとき: [`GraphicsError::Disabled`]
    /// - 終了した[`Dx`]か別の[`Dx`]のバッファのとき: [`Error::HandleOwnerMismatch`]
    pub fn set_index_buffer_data<I: BufferIndex>(
        &self,
        set_index: usize,
        indices: &[I],
        index_buffer: &IndexBuffer<I>,
    ) -> Result<(), Error> {
        let resource = index_buffer.0.get(self.enter())?;
        self.set_buffer_data(resource, set_index, indices)
    }

    /// 索引バッファの`range`の番号を、`f`で読み書きし、GPUに送ります。`f`の戻り値を返します。
    /// `GetBufferIndexBuffer`で得たアドレスに書き込み、`UpdateIndexBuffer`を呼ぶことに当たります。
    ///
    /// `f`には、`range`の番号の複製を渡します。`f`の中で同じバッファの同じ範囲を変えても、`f`の結果に替わります。
    ///
    /// # Errors
    ///
    /// どの場合も、`f`を呼ばず、内容は変わりません。
    ///
    /// - `range`がバッファからはみ出すときと、始めが終わりより後のとき: [`CoreError::InvalidArgument`]
    /// - 描画を使わない設定のとき: [`GraphicsError::Disabled`]
    /// - 終了した[`Dx`]か別の[`Dx`]のバッファのとき: [`Error::HandleOwnerMismatch`]
    #[doc(alias = "GetBufferIndexBuffer")]
    pub fn update_index_buffer<I: BufferIndex, R>(
        &self,
        index_buffer: &IndexBuffer<I>,
        range: impl RangeBounds<usize>,
        f: impl FnOnce(&mut [I]) -> R,
    ) -> Result<R, Error> {
        let resource = index_buffer.0.get(self.enter())?;
        self.update_buffer(resource, range, f)
    }

    /// 頂点バッファを使う1回の描画で描ける、図形の数の上限を返します。`GetMaxPrimitiveCount`に当たります。
    ///
    /// 上限は、デバイスの機能レベルで決まります。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のとき、[`GraphicsError::Disabled`]を返します。
    pub fn max_primitive_count(&self) -> Result<u32, Error> {
        let level = self.enter().graphics.get()?.device.feature_level;
        Ok(Limits::new(level).max_primitive_count)
    }

    /// 描画に使える、最も大きい頂点の番号を返します。`GetMaxVertexIndex`に当たります。
    ///
    /// 上限は、デバイスの機能レベルで決まります。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のとき、[`GraphicsError::Disabled`]を返します。
    pub fn max_vertex_index(&self) -> Result<u32, Error> {
        let level = self.enter().graphics.get()?.device.feature_level;
        Ok(Limits::new(level).max_vertex_index)
    }
}

/// `format`の番号を使える機能レベルかを確かめる。
fn check_index_format(level: FeatureLevel, format: DXGI_FORMAT) -> Result<(), GraphicsError> {
    let required = if format == DXGI_FORMAT_R32_UINT {
        FeatureLevel::Level9_2
    } else {
        FeatureLevel::Level9_1
    };
    if level < required {
        return Err(GraphicsError::UnsupportedFeatureLevel { required });
    }
    Ok(())
}

/// 頂点バッファを使う描画の関数です。
///
/// 名前に`polygon`が付く関数は、バッファの全体を、3つの頂点ごとの三角形として描きます。`primitive`が付く関数は、
/// [`PrimitiveType`]で図形の種類を、`range`で使う部分を選びます。`range`は、`..`(全体)や`12..24`のように書きます。
/// `range`が空なら、何も描きません。
///
/// `indexed`が付く関数は、使う頂点を索引バッファの番号で指定します。`range`は、索引バッファの中の範囲です。
/// `base_vertex`の値を番号に足すので、1つの頂点バッファに複数の形を入れても、番号を書き換えずに済みます。
///
/// 続けて描く種類([`PrimitiveType::LineStrip`]と[`PrimitiveType::TriangleStrip`])では、番号の型の最大の値
/// (`u16::MAX`か`u32::MAX`)で図形が切れ、次の番号から新しい図形を始めます。機能レベル10.0以上が必要です。
///
/// Direct3D 11は[`PrimitiveType::TriangleFan`]を扱わないため、描くたびに、三角形ごとの番号に直してGPUへ送ります。
/// 何度も描くなら、三角形ごとの番号を入れた索引バッファと[`PrimitiveType::TriangleList`]を使う方が速くなります。
///
/// 描画は、すぐにGPUへ命令します。後でバッファの内容を変えても、描いたものは変わりません。
///
/// # 通常の描画
///
/// 名前に`to_shader`が付かない関数は、[`Vertex3d`]の頂点バッファを、[`Dx::draw_primitive_3d`]などと同じように描きます。
/// `graph`と`trans`、カメラ、ライト、マテリアル、フォグなどの設定の扱いも同じです。
/// 頂点は、[`Dx::set_transform_to_world`]の行列で動かせます。原点から遠い場所に描くときは、頂点の座標を大きくせずに、
/// 行列で動かします。頂点の座標は[`f32`]で計算するので、座標が大きいと位置がずれます。行列は[`f64`]で計算します。
///
/// 頂点の色とアルファに輝度などを掛けた結果を、途中で8ビットに丸めません。そのため、[`Dx::set_draw_alpha_test`]の基準の
/// 近くのアルファや、[`BlendMode::Alpha`](crate::BlendMode::Alpha)などで捨てられる0に近いアルファでは、描く画素が
/// [`Dx::draw_primitive_3d`]と違うことがあります。
///
/// # 利用者のシェーダーを使う描画
///
/// 名前に`to_shader`が付く関数は、[`Vertex3dShader`]の頂点バッファを、[`Dx::set_use_vertex_shader`]と
/// [`Dx::set_use_pixel_shader`]で設定したシェーダーで描きます。座標の変換や色の計算は、シェーダーでします。
/// ブレンドモード、カリング、描く範囲、Zバッファの設定には従います。
/// 頂点シェーダーを設定していないときと、シェーダーが読めるライブラリの定数は、[`Dx::draw_primitive_3d_to_shader`]などの
/// 頂点を渡す関数と同じです。
///
/// 次の描画では、頂点シェーダーの`SV_VertexID`が、頂点バッファの中の位置になります。
///
/// - [`PrimitiveType::TriangleFan`]の描画
/// - 続けて描かない種類で、`range`の中の最大の番号が、[`u16`]の65535である描画
///
/// ほかの描画では、Direct3D 11の決まりどおり、番号を使わなければ0から数えた順番、使えば`base_vertex`を足す前の番号になります。
///
/// ```no_run
/// # fn example(
/// #     dx: &dxrust::Dx,
/// #     vertices: &[dxrust::Vertex3dShader],
/// # ) -> Result<(), dxrust::Error> {
/// use dxrust::PrimitiveType;
///
/// let vertex_shader = dx.load_vertex_shader("Mesh.vso")?;
/// let pixel_shader = dx.load_pixel_shader("Mesh.pso")?;
/// let buffer = dx.create_vertex_buffer(vertices.len())?;
/// dx.set_vertex_buffer_data(0, vertices, &buffer)?;
///
/// dx.set_use_vertex_shader(Some(&vertex_shader))?;
/// dx.set_use_pixel_shader(Some(&pixel_shader))?;
/// dx.draw_primitive_3d_to_shader_use_vertex_buffer(&buffer, PrimitiveType::TriangleStrip, ..)?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// すべての関数に共通のエラーは、次のとおりです。
///
/// - `range`がバッファからはみ出すときと、始めが終わりより後のとき: [`CoreError::InvalidArgument`]
/// - 使う頂点か番号の数が、図形を作れる数でないとき: [`CoreError::InvalidArgument`]。条件は[`Dx::draw_primitive_3d`]と同じです。
/// - 図形の数が、[`Dx::max_primitive_count`]より多いとき: [`CoreError::InvalidArgument`]
/// - [`PrimitiveType::TriangleFan`]の図形の数が357913941を超えるとき: [`CoreError::InvalidArgument`]
/// - 続けて描かない種類で、`range`の番号の数が1073741823を超え、その中の最大の番号が[`u16`]の65535のとき:
///   [`CoreError::InvalidArgument`]
/// - 番号に`base_vertex`を足した値が、負の値か、頂点バッファの頂点の数以上のとき: [`CoreError::InvalidArgument`]。
///   図形を切る番号は除きます。
/// - デバイスの機能レベルが10.0未満で、番号で図形を切るときと、索引バッファで[`PrimitiveType::PointList`]を描くとき:
///   [`GraphicsError::UnsupportedFeatureLevel`]
/// - 終了した[`Dx`]か別の[`Dx`]のバッファのとき: [`Error::HandleOwnerMismatch`]
/// - 描画を使わない設定のときと、描画に失敗したとき: [`Error::Graphics`]
///
/// 通常の描画では、次のエラーもあります。
///
/// - カメラから見た頂点の位置が、`f32`で表せる範囲を超えることがあるとき: [`CoreError::InvalidArgument`]。バッファのすべての頂点の、
///   座標の絶対値の最大から判断します。[`Dx::set_vertical_fog_enable`]が有効なら、ワールド座標のY座標も同じように判断します。
/// - `graph`を使えないとき: [`Dx::draw_graph`]と同じです。
///
/// 利用者のシェーダーを使う描画では、`range`が空でなければ、次のエラーもあります。
///
/// - ピクセルシェーダーを設定していないとき: [`CoreError::InvalidArgument`]
/// - 頂点シェーダーを設定していないときに、カメラから見た頂点の位置が、`f32`で表せる範囲を超えることがあるとき:
///   [`CoreError::InvalidArgument`]。バッファのすべての頂点の、座標の絶対値の最大から判断します。
/// - 頂点シェーダーが、[`Vertex3dShader`]にない値を読むとき: [`GraphicsError::VertexLayoutMismatch`]
/// - 描画先にしている画像を、[`Dx::set_use_texture_to_shader`]で設定しているとき: [`GraphicsError::DrawScreenInUse`]
/// - 描画先の組み合わせを使えないとき: [`GraphicsError::RenderTargetMismatch`]
/// - シャドウマップに描いている間([`Dx::shadow_map_draw`])に呼んだとき: [`GraphicsError::ShadowMapDrawing`]
impl Dx {
    /// 頂点バッファの全体を、三角形として描きます。`DrawPolygon3D_UseVertexBuffer`に当たります。
    pub fn draw_polygon_3d_use_vertex_buffer(
        &self,
        vertex_buffer: &VertexBuffer<Vertex3d>,
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        self.draw_primitive_3d_use_vertex_buffer(
            vertex_buffer,
            PrimitiveType::TriangleList,
            ..,
            graph,
            trans,
        )
    }

    /// 頂点バッファの`range`の頂点を、`primitive_type`の図形として描きます。
    /// `DrawPrimitive3D_UseVertexBuffer`と`DrawPrimitive3D_UseVertexBuffer2`に当たります。
    #[doc(alias = "DrawPrimitive3D_UseVertexBuffer2")]
    pub fn draw_primitive_3d_use_vertex_buffer(
        &self,
        vertex_buffer: &VertexBuffer<Vertex3d>,
        primitive_type: PrimitiveType,
        range: impl RangeBounds<usize>,
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let vertices = vertex_buffer.0.get(inner)?;
        let painter = self.polygon_painter(graph)?;
        let device = &inner.graphics.get()?.device;
        match vertex_geometry(device, vertices, primitive_type, &range)? {
            Some(geometry) => painter.draw_buffer_3d(&geometry, vertices.extent(), trans),
            None => Ok(()),
        }
    }

    /// 索引バッファの全体の番号で、三角形を描きます。`DrawPolygonIndexed3D_UseVertexBuffer`に当たります。
    pub fn draw_polygon_indexed_3d_use_vertex_buffer<I: BufferIndex>(
        &self,
        vertex_buffer: &VertexBuffer<Vertex3d>,
        index_buffer: &IndexBuffer<I>,
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        self.draw_primitive_indexed_3d_use_vertex_buffer(
            vertex_buffer,
            index_buffer,
            PrimitiveType::TriangleList,
            0,
            ..,
            graph,
            trans,
        )
    }

    /// 索引バッファの`range`の番号に`base_vertex`を足した頂点を、`primitive_type`の図形として描きます。
    /// `DrawPrimitiveIndexed3D_UseVertexBuffer`と`DrawPrimitiveIndexed3D_UseVertexBuffer2`に当たります。
    #[doc(alias = "DrawPrimitiveIndexed3D_UseVertexBuffer2")]
    #[expect(
        clippy::too_many_arguments,
        reason = "DxLibと同じ引数にし、描く範囲も選べるようにするため"
    )]
    pub fn draw_primitive_indexed_3d_use_vertex_buffer<I: BufferIndex>(
        &self,
        vertex_buffer: &VertexBuffer<Vertex3d>,
        index_buffer: &IndexBuffer<I>,
        primitive_type: PrimitiveType,
        base_vertex: i32,
        range: impl RangeBounds<usize>,
        graph: Option<&Graph>,
        trans: bool,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let vertices = vertex_buffer.0.get(inner)?;
        let buffers = (vertices, index_buffer.0.get(inner)?);
        let painter = self.polygon_painter(graph)?;
        let device = &inner.graphics.get()?.device;
        match indexed_geometry(device, buffers, primitive_type, base_vertex, &range)? {
            Some(geometry) => painter.draw_buffer_3d(&geometry, vertices.extent(), trans),
            None => Ok(()),
        }
    }

    /// 頂点バッファの全体を、利用者のシェーダーで、三角形として描きます。`DrawPolygon3DToShader_UseVertexBuffer`に当たります。
    pub fn draw_polygon_3d_to_shader_use_vertex_buffer(
        &self,
        vertex_buffer: &VertexBuffer<Vertex3dShader>,
    ) -> Result<(), Error> {
        self.draw_primitive_3d_to_shader_use_vertex_buffer(
            vertex_buffer,
            PrimitiveType::TriangleList,
            ..,
        )
    }

    /// 頂点バッファの`range`の頂点を、利用者のシェーダーで、`primitive_type`の図形として描きます。
    /// `DrawPrimitive3DToShader_UseVertexBuffer`と`DrawPrimitive3DToShader_UseVertexBuffer2`に当たります。
    #[doc(alias = "DrawPrimitive3DToShader_UseVertexBuffer2")]
    pub fn draw_primitive_3d_to_shader_use_vertex_buffer(
        &self,
        vertex_buffer: &VertexBuffer<Vertex3dShader>,
        primitive_type: PrimitiveType,
        range: impl RangeBounds<usize>,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let vertices = vertex_buffer.0.get(inner)?;
        let device = &inner.graphics.get()?.device;
        let geometry = vertex_geometry(device, vertices, primitive_type, &range)?;
        inner.draw_shader_geometry(geometry.as_ref(), vertices)
    }

    /// 索引バッファの全体の番号で、利用者のシェーダーを使って三角形を描きます。
    /// `DrawPolygonIndexed3DToShader_UseVertexBuffer`に当たります。
    pub fn draw_polygon_indexed_3d_to_shader_use_vertex_buffer<I: BufferIndex>(
        &self,
        vertex_buffer: &VertexBuffer<Vertex3dShader>,
        index_buffer: &IndexBuffer<I>,
    ) -> Result<(), Error> {
        self.draw_primitive_indexed_3d_to_shader_use_vertex_buffer(
            vertex_buffer,
            index_buffer,
            PrimitiveType::TriangleList,
            0,
            ..,
        )
    }

    /// 索引バッファの`range`の番号に`base_vertex`を足した頂点を、利用者のシェーダーで、`primitive_type`の図形として描きます。
    /// `DrawPrimitiveIndexed3DToShader_UseVertexBuffer`と`DrawPrimitiveIndexed3DToShader_UseVertexBuffer2`に当たります。
    #[doc(alias = "DrawPrimitiveIndexed3DToShader_UseVertexBuffer2")]
    pub fn draw_primitive_indexed_3d_to_shader_use_vertex_buffer<I: BufferIndex>(
        &self,
        vertex_buffer: &VertexBuffer<Vertex3dShader>,
        index_buffer: &IndexBuffer<I>,
        primitive_type: PrimitiveType,
        base_vertex: i32,
        range: impl RangeBounds<usize>,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let buffers = (vertex_buffer.0.get(inner)?, index_buffer.0.get(inner)?);
        let device = &inner.graphics.get()?.device;
        let geometry = indexed_geometry(device, buffers, primitive_type, base_vertex, &range)?;
        inner.draw_shader_geometry(geometry.as_ref(), buffers.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 機能レベルごとの上限() {
        use FeatureLevel::*;
        for (level, max_vertex_index, max_primitive_count) in [
            (Level9_1, 65534, 65535),
            (Level9_2, 1_048_575, 1_048_575),
            (Level9_3, 1_048_575, 1_048_575),
            (Level10_0, u32::MAX, u32::MAX),
            (Level10_1, u32::MAX, u32::MAX),
            (Level11_0, u32::MAX, u32::MAX),
            (Level11_1, u32::MAX, u32::MAX),
        ] {
            let expected = Limits {
                max_vertex_index,
                max_primitive_count,
            };
            assert_eq!(Limits::new(level), expected, "{level:?}");

            let required = Level9_2;
            let expected = if level == Level9_1 {
                Err(GraphicsError::UnsupportedFeatureLevel { required })
            } else {
                Ok(())
            };
            let result = check_index_format(level, u32::FORMAT);
            assert_eq!(result, expected, "{level:?}");
            assert_eq!(check_index_format(level, u16::FORMAT), Ok(()), "{level:?}");
        }
    }

    #[test]
    fn 図形の数の上限を超えると描けない() {
        use PrimitiveType::*;
        let limits = Limits {
            max_vertex_index: 0,
            max_primitive_count: 4,
        };
        // 上限の4つの図形を描く、頂点の数と、次に多い頂点の数。
        for (primitive_type, num, next) in [
            (PointList, 4, 5),
            (LineList, 8, 10),
            (LineStrip, 5, 6),
            (TriangleList, 12, 15),
            (TriangleStrip, 6, 7),
            (TriangleFan, 6, 7),
        ] {
            assert_eq!(limits.check("range", primitive_type, 0), Ok(()));
            assert_eq!(limits.check("range", primitive_type, num), Ok(()));
            let error = limits.check("range", primitive_type, next).unwrap_err();
            assert!(
                matches!(error, CoreError::InvalidArgument { name: "range", .. }),
                "{primitive_type:?} {error:?}"
            );
        }
    }

    #[test]
    fn 並べ直した番号の大きさを確かめる() {
        // 1つの三角形は12バイトになる。
        const MAX_TRIANGLES: usize = u32::MAX as usize / 12;
        assert_eq!(MAX_TRIANGLES, 357_913_941);
        for num in [0, 3, MAX_TRIANGLES + 2] {
            assert_eq!(
                check_order_size("range", PrimitiveType::TriangleFan, num),
                Ok(())
            );
        }
        const MAX_INDICES: usize = u32::MAX as usize / 4;
        assert_eq!(
            check_order_size("range", PrimitiveType::LineList, MAX_INDICES),
            Ok(())
        );
        for (primitive_type, num) in [
            (PrimitiveType::TriangleFan, MAX_TRIANGLES + 3),
            (PrimitiveType::TriangleFan, u32::MAX as usize),
            (PrimitiveType::LineList, MAX_INDICES + 1),
        ] {
            let error = check_order_size("range", primitive_type, num).unwrap_err();
            assert!(
                matches!(error, CoreError::InvalidArgument { name: "range", .. }),
                "{error:?}"
            );
        }
    }

    #[test]
    fn 点の番号と図形を切る番号は機能レベル10_0以上で使える() {
        use FeatureLevel::*;
        use PrimitiveType::*;
        let used = Some((0, 2));
        for level in [
            Level9_1, Level9_2, Level9_3, Level10_0, Level10_1, Level11_0, Level11_1,
        ] {
            let required = Level10_0;
            let limited = if level < required {
                Err(GraphicsError::UnsupportedFeatureLevel { required })
            } else {
                Ok(())
            };
            let check = |primitive_type, min_max, has_cut| {
                check_index_level(level, primitive_type, IndexScan { min_max, has_cut })
            };
            for primitive_type in [
                LineList,
                LineStrip,
                TriangleList,
                TriangleStrip,
                TriangleFan,
            ] {
                assert_eq!(check(primitive_type, used, false), Ok(()), "{level:?}");
                assert_eq!(check(primitive_type, used, true), limited, "{level:?}");
                assert_eq!(check(primitive_type, None, true), limited, "{level:?}");
            }
            assert_eq!(check(PointList, used, false), limited, "{level:?}");
            assert_eq!(check(PointList, None, false), Ok(()), "{level:?}");
        }
    }

    #[test]
    fn 範囲を確かめる() {
        let ok = |range: Range<usize>| Ok(range);
        assert_eq!(check_range("r", &(..), 5), ok(0..5));
        assert_eq!(check_range("r", &(2..), 5), ok(2..5));
        assert_eq!(check_range("r", &(..3), 5), ok(0..3));
        assert_eq!(check_range("r", &(1..=4), 5), ok(1..5));
        assert_eq!(check_range("r", &(5..5), 5), ok(5..5));
        let excluded = (Bound::Excluded(1), Bound::Excluded(4));
        assert_eq!(check_range("r", &excluded, 5), ok(2..4));

        let max = usize::MAX;
        assert!(check_range("r", &(0..6), 5).is_err());
        assert!(check_range("r", &(1..=5), 5).is_err());
        assert!(check_range("r", &(6..), 5).is_err());
        #[expect(clippy::reversed_empty_ranges, reason = "逆の範囲を断ることを試すため")]
        let reversed = 3..2;
        assert!(check_range("r", &reversed, 5).is_err());
        assert!(check_range("r", &(0..=max), 5).is_err());
        assert!(check_range("r", &(Bound::Excluded(max), Bound::Unbounded), 5).is_err());
    }

    #[test]
    fn 番号の最小と最大と図形を切る番号を調べる() {
        let scan = |indices: &[u32], cut| {
            let IndexScan { min_max, has_cut } = IndexScan::new(indices.iter().copied(), cut);
            (min_max, has_cut)
        };
        assert_eq!(scan(&[], Some(9)), (None, false));
        assert_eq!(scan(&[3], None), (Some((3, 3)), false));
        assert_eq!(scan(&[4, 9, 2, 5], None), (Some((2, 9)), false));
        assert_eq!(scan(&[4, 9, 2, 5], Some(9)), (Some((2, 5)), true));
        assert_eq!(scan(&[9, 9], Some(9)), (None, true));
        assert_eq!(<u16 as BufferIndex>::CUT, 0xffff);
        assert_eq!(<u32 as BufferIndex>::CUT, 0xffff_ffff);
    }

    #[test]
    fn gpuに送る並びは宣言した大きさと一致する() {
        fn check<T: Element>() {
            let mut bytes = Vec::new();
            T::ZERO.append_to(&mut bytes);
            assert_eq!(bytes.len(), T::BYTE, "{}", T::NAME);
        }
        check::<Vertex3d>();
        check::<Vertex3dShader>();
        check::<u16>();
        check::<u32>();
        // 原典の`VERTEX3DSHADER`と同じ大きさ。
        assert_eq!(<Vertex3dShader as Element>::BYTE, 88);
        assert_eq!(Vertex3dShader::ZERO, Vertex3dShader::default());
    }
}
