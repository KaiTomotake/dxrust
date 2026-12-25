//! 渡された頂点を、利用者のシェーダーで描く処理と、シェーダーに渡す頂点の接線の計算。

use std::cell::RefCell;

use dxrust_core::{
    ColorU8,
    Error as CoreError,
    math::{Vector, VectorD},
};
use dxrust_model::{face_tangents, orthonormal_tangents};
use windows::Win32::Graphics::{
    Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
    Direct3D11::{
        D3D11_BIND_FLAG,
        D3D11_BIND_INDEX_BUFFER,
        D3D11_BIND_VERTEX_BUFFER,
        D3D11_MAP_WRITE_DISCARD,
        D3D11_MAPPED_SUBRESOURCE,
        ID3D11Buffer,
    },
    Dxgi::Common::DXGI_FORMAT,
};

use super::{
    BillboardStyle,
    Graph,
    batch::{Geometry, create_buffer},
    billboard::BOARD_INDICES,
    device::{Device, FeatureLevel},
    polygon::{PrimitiveType, Vertex2d, Vertex3d, check_position, check_position_2d},
    user_shader::ShaderDraw,
    vertex_buffer::{
        BufferIndex,
        IndexScan,
        Limits,
        ShaderVertex2dLayout,
        Vertex3dShader,
        VertexLayout,
        check_index_level,
        check_order_size,
        is_strip,
        position_extent,
        primitive_topology,
    },
};
use crate::{Dx, Error, GraphicsError, error::OsResultExt as _};

/// 利用者のシェーダーに渡す、2D描画の頂点です。DxLibの`VERTEX2DSHADER`に当たります。
///
/// [`Dx::draw_primitive_2d_to_shader`]などで描きます。
#[derive(Debug, Clone, Copy, PartialEq)]
#[doc(alias = "VERTEX2DSHADER")]
pub struct Vertex2dShader {
    /// 画面の座標とZ値。Z値は、手前が0、奥が1です。
    pub position: Vector,
    /// 視点からの奥行きの逆数。[`Vertex2d::rhw`]と同じです。
    pub rhw: f32,
    /// テクスチャの座標。
    pub uv: (f32, f32),
    /// 補助のテクスチャの座標。
    pub sub_uv: (f32, f32),
    /// 拡散反射光の色。
    pub diffuse: ColorU8,
    /// 鏡面反射光の色。
    pub specular: ColorU8,
}

mod sealed {
    use super::CoreError;

    /// GPUに送れる頂点。クレートの外からは、名前を参照できず、実装もできない。項目は内部用で、互換性を保証しない。
    pub trait ShaderVertex: Copy {
        /// 画面の座標を持つ、2Dの頂点か。
        const IS_2D: bool;
        /// `Vertex2dShader`か`Vertex3dShader`のすべての値を持つか。
        const HAS_ALL_VALUES: bool;
        /// GPUに送るときの、1つの頂点のバイト数。
        const BYTE: usize;

        /// GPUに送るバイト列を、`bytes`の後に加える。描けない値なら`Error`を返す。
        ///
        /// `depth`は、手前が0、奥が1のZ値を、Zバッファの値にする関数。
        fn append_to(
            &self,
            depth: &dyn Fn(f32) -> f32,
            bytes: &mut Vec<u8>,
        ) -> Result<(), CoreError>;
    }
}

use sealed::ShaderVertex;

/// [`Dx::draw_primitive_2d_to_shader`]などで描ける頂点です。[`Vertex2dShader`]と[`Vertex2d`]が実装しています。
///
/// ほかの型には実装できません。項目は内部用で、互換性を保証しません。
pub trait ShaderVertex2d: ShaderVertex {}

/// [`Dx::draw_primitive_3d_to_shader`]などで描ける頂点です。[`Vertex3dShader`]と[`Vertex3d`]が実装しています。
///
/// ほかの型には実装できません。項目は内部用で、互換性を保証しません。
pub trait ShaderVertex3d: ShaderVertex {
    #[doc(hidden)]
    fn position(&self) -> Vector;
}

fn append_floats(bytes: &mut Vec<u8>, values: &[f32]) {
    bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
}

impl ShaderVertex for Vertex2dShader {
    const IS_2D: bool = true;
    const HAS_ALL_VALUES: bool = true;
    const BYTE: usize = size_of::<ShaderVertex2dLayout>();

    fn append_to(&self, depth: &dyn Fn(f32) -> f32, bytes: &mut Vec<u8>) -> Result<(), CoreError> {
        let w = check_position_2d(self.position, self.rhw)?;
        let Vector { x, y, z } = self.position;
        // `ShaderVertex2dLayout`の順に並べる。
        append_floats(bytes, &[x, y, depth(z), w]);
        for ColorU8 { r, g, b, a } in [self.diffuse, self.specular] {
            bytes.extend([r, g, b, a]);
        }
        append_floats(bytes, &[self.uv.0, self.uv.1, self.sub_uv.0, self.sub_uv.1]);
        Ok(())
    }
}

impl ShaderVertex2d for Vertex2dShader {}

impl ShaderVertex for Vertex2d {
    const IS_2D: bool = true;
    const HAS_ALL_VALUES: bool = false;
    const BYTE: usize = Vertex2dShader::BYTE;

    fn append_to(&self, depth: &dyn Fn(f32) -> f32, bytes: &mut Vec<u8>) -> Result<(), CoreError> {
        let Self {
            position,
            rhw,
            uv,
            diffuse,
        } = *self;
        let vertex = Vertex2dShader {
            position,
            rhw,
            uv,
            sub_uv: (0.0, 0.0),
            diffuse,
            specular: ColorU8::default(),
        };
        vertex.append_to(depth, bytes)
    }
}

impl ShaderVertex2d for Vertex2d {}

impl ShaderVertex for Vertex3dShader {
    const IS_2D: bool = false;
    const HAS_ALL_VALUES: bool = true;
    const BYTE: usize = Self::LAYOUT_BYTE;

    fn append_to(&self, _depth: &dyn Fn(f32) -> f32, bytes: &mut Vec<u8>) -> Result<(), CoreError> {
        self.append_layout_to(bytes);
        Ok(())
    }
}

impl ShaderVertex3d for Vertex3dShader {
    fn position(&self) -> Vector {
        self.position
    }
}

impl ShaderVertex for Vertex3d {
    const IS_2D: bool = false;
    const HAS_ALL_VALUES: bool = false;
    const BYTE: usize = Vertex3dShader::LAYOUT_BYTE;

    fn append_to(&self, depth: &dyn Fn(f32) -> f32, bytes: &mut Vec<u8>) -> Result<(), CoreError> {
        let Self {
            position,
            normal,
            uv,
            diffuse,
            specular,
        } = *self;
        let vertex = Vertex3dShader {
            position,
            normal,
            uv,
            diffuse,
            specular,
            ..Default::default()
        };
        vertex.append_to(depth, bytes)
    }
}

impl ShaderVertex3d for Vertex3d {
    fn position(&self) -> Vector {
        self.position
    }
}

/// 描くたびに内容を替えるバッファと、そのバイト数。足りなくなったら、大きいものに替える。
#[derive(Default)]
struct StreamBuffer(RefCell<Option<(ID3D11Buffer, usize)>>);

impl StreamBuffer {
    const MIN_BYTE: usize = 1 << 16;
    /// 2の累乗の大きさに切り上げる上限。
    const MAX_ROUND_BYTE: usize = 1 << 26;

    /// 前の内容を捨てて`bytes`を書き込み、書き込んだバッファを返す。`bytes`は、4GiBより小さくなければならない。
    fn write(
        &self,
        device: &Device,
        bind: D3D11_BIND_FLAG,
        bytes: &[u8],
    ) -> Result<ID3D11Buffer, GraphicsError> {
        let mut current = self.0.borrow_mut();
        let buffer = match &*current {
            Some((buffer, capacity)) if *capacity >= bytes.len() => buffer.clone(),
            _ => {
                // 大きなバッファは、余分なメモリを使わないように、ちょうどの大きさにする。
                let capacity = if bytes.len() <= Self::MAX_ROUND_BYTE {
                    bytes.len().next_power_of_two().max(Self::MIN_BYTE)
                } else {
                    bytes.len()
                };
                let buffer = create_buffer(device, capacity, bind, true)?;
                *current = Some((buffer.clone(), capacity));
                buffer
            }
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: バッファは、同じデバイスで、`bytes`以上の大きさの、CPUから書き込めるものとして作った。
        // `WRITE_DISCARD`では、GPUが使っている以前の内容とは別の領域に書き込む。
        unsafe {
            let context = &device.context;
            context
                .Map(&buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
                .os("Map")?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.pData.cast(), bytes.len());
            context.Unmap(&buffer, 0);
        }
        Ok(buffer)
    }
}

/// 利用者のシェーダーで描く頂点と番号を、GPUに送るバッファ。
#[derive(Default)]
pub(super) struct ShaderDrawBuffers {
    vertices: StreamBuffer,
    indices: StreamBuffer,
}

impl ShaderDrawBuffers {
    /// `vertex_num`より小さい番号と、図形を切る番号(`u32::MAX`)が並ぶ`indices`を書き込む。
    fn write_indices(
        &self,
        device: &Device,
        vertex_num: usize,
        indices: &[u32],
    ) -> Result<(ID3D11Buffer, DXGI_FORMAT), GraphicsError> {
        // 機能レベル9.1でも使えるように、できるだけ16ビットにする。16ビットの最大の値は、図形を切る番号になる。
        let is_small = vertex_num <= usize::from(u16::MAX);
        let (format, bytes): (_, Vec<u8>) = if is_small {
            let indices = indices.iter().map(|&index| index as u16);
            (u16::FORMAT, indices.flat_map(u16::to_le_bytes).collect())
        } else {
            let indices = indices.iter().copied();
            (u32::FORMAT, indices.flat_map(u32::to_le_bytes).collect())
        };
        let buffer = (self.indices).write(device, D3D11_BIND_INDEX_BUFFER, &bytes)?;
        Ok((buffer, format))
    }
}

/// 描く番号を、図形を切る番号を`u32::MAX`にして返す。描くものがなければ`None`。
fn draw_indices<I: BufferIndex>(
    level: FeatureLevel,
    vertex_num: usize,
    indices: &[I],
    primitive_type: PrimitiveType,
) -> Result<Option<Vec<u32>>, Error> {
    let num = indices.len();
    Limits::new(level).check("indices", primitive_type, num)?;
    let cut = is_strip(primitive_type).then_some(I::CUT);
    let scan = IndexScan::new(indices.iter().map(|&index| index.into()), cut);
    let Some((_, max)) = scan.min_max else {
        return Ok(None);
    };
    if max as usize >= vertex_num {
        let reason = "頂点の数より小さい番号にしてください";
        return Err(CoreError::invalid_argument("indices", reason).into());
    }
    check_index_level(level, primitive_type, scan)?;
    check_order_size("indices", primitive_type, num)?;
    let index = |i: usize| {
        let index: u32 = indices[i].into();
        if Some(index) == cut { u32::MAX } else { index }
    };
    Ok(Some(if primitive_topology(primitive_type).is_some() {
        (0..num).map(index).collect()
    } else {
        // Direct3D 11にない種類は、三角形ごとの番号で描く。
        primitive_type.order(num).into_iter().map(index).collect()
    }))
}

impl Dx {
    /// `vertices`を、`indices`があればその順に、利用者のシェーダーで描く。`texture`は、`ShaderDraw::texture`と同じ。
    fn draw_shader_vertices<V: ShaderVertex, I: BufferIndex>(
        &self,
        vertices: &[V],
        indices: Option<&[I]>,
        primitive_type: PrimitiveType,
        texture: Option<&Graph>,
        extent: (&'static str, &dyn Fn() -> f32),
    ) -> Result<(), Error> {
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        let device = &graphics.device;
        let level = device.feature_level;
        let limits = Limits::new(level);
        let num = vertices.len();
        let order = match indices {
            Some(indices) => match draw_indices(level, num, indices, primitive_type)? {
                Some(order) => Some(order),
                None => return Ok(()),
            },
            None => {
                limits.check("vertices", primitive_type, num)?;
                if num == 0 {
                    return Ok(());
                }
                match primitive_topology(primitive_type) {
                    Some(_) => None,
                    None => {
                        check_order_size("vertices", primitive_type, num)?;
                        let order = primitive_type.order(num);
                        Some(order.into_iter().map(|index| index as u32).collect())
                    }
                }
            }
        };
        let bytes = num as u64 * V::BYTE as u64;
        if num as u64 > u64::from(limits.max_vertex_index) + 1 || bytes > u64::from(u32::MAX) {
            let reason = "GPUが扱える数にしてください";
            return Err(CoreError::invalid_argument("vertices", reason).into());
        }

        let mut data = Vec::with_capacity(bytes as usize);
        for vertex in vertices {
            vertex.append_to(&|z| device.depth(z), &mut data)?;
        }
        let buffers = &graphics.shader_draw_buffers;
        let buffer = (buffers.vertices).write(device, D3D11_BIND_VERTEX_BUFFER, &data)?;
        let index_num = order.as_ref().map_or(num, Vec::len);
        let geometry = Geometry {
            vertices: Some((buffer, V::BYTE as u32)),
            skin: None,
            indices: (order.as_deref())
                .map(|order| buffers.write_indices(device, num, order))
                .transpose()?,
            primitive_topology: primitive_topology(primitive_type)
                .unwrap_or(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST),
            topology: primitive_type.topology(),
            num: index_num as u32,
            start: 0,
            base_vertex: 0,
        };
        let draw = ShaderDraw {
            geometry: &geometry,
            layout: Some(match (V::IS_2D, V::HAS_ALL_VALUES) {
                (true, false) => VertexLayout::Vertex2d,
                (true, true) => VertexLayout::Vertex2dShader,
                (false, false) => VertexLayout::Vertex3d,
                (false, true) => VertexLayout::Vertex3dShader,
            }),
            texture,
        };
        inner.draw_with_user_shader(&draw, !V::IS_2D, extent)
    }

    fn draw_shader_vertices_2d<V: ShaderVertex2d, I: BufferIndex>(
        &self,
        vertices: &[V],
        indices: Option<&[I]>,
        primitive_type: PrimitiveType,
    ) -> Result<(), Error> {
        // 2Dの頂点では、範囲を調べない。
        self.draw_shader_vertices(
            vertices,
            indices,
            primitive_type,
            None,
            ("vertices", &|| 0.0),
        )
    }

    fn draw_shader_vertices_3d<V: ShaderVertex3d, I: BufferIndex>(
        &self,
        vertices: &[V],
        indices: Option<&[I]>,
        primitive_type: PrimitiveType,
    ) -> Result<(), Error> {
        let extent = || position_extent(vertices.iter().map(V::position));
        self.draw_shader_vertices(
            vertices,
            indices,
            primitive_type,
            None,
            ("vertices", &extent),
        )
    }
}

/// 頂点を渡して、利用者のシェーダーで描く関数です。
///
/// 名前に`polygon`が付く関数は、3つの頂点ごとに三角形を描きます。`primitive`が付く関数は、[`PrimitiveType`]で
/// 図形の種類を選びます。`indexed`が付く関数は、使う頂点を、`u16`か`u32`の番号で指定します。
/// 番号を使う関数では番号が、ほかの関数では頂点が空なら、シェーダーの設定などを調べずに、何も描かずに成功します。
/// [`PrimitiveType::LineStrip`]と[`PrimitiveType::TriangleStrip`]では、
/// 番号の型の最大の値(`u16::MAX`か`u32::MAX`)で図形が切れ、次の番号から新しい図形を始めます。
/// 図形を切るには、機能レベル10.0以上が必要です。
///
/// 描く色は、[`Dx::set_use_pixel_shader`]で設定したピクセルシェーダーが決めます。画像は、[`Dx::set_use_texture_to_shader`]で
/// 渡します。[`Dx::set_draw_bright`]の輝度などを使うかも、シェーダーが決めます。
/// ブレンドモード、カリング、描く範囲、Zバッファの設定には従います。[`Dx::set_use_geometry_shader`]で設定した
/// ジオメトリシェーダーも使います。
///
/// 描画は、すぐにGPUへ命令します。同じ頂点を何度も描くなら、頂点バッファを使う
/// [`Dx::draw_primitive_3d_to_shader_use_vertex_buffer`]の方が速くなります。
///
/// # 2D描画
///
/// 名前に`2d`が付く関数は、[`Vertex2dShader`]か[`Vertex2d`]の頂点を、画面の座標に描きます。
/// 座標は、[`Dx::set_transform_to_2d`]の行列だけで変換します。頂点シェーダーは、いつもライブラリのものを使い、
/// [`Dx::set_use_vertex_shader`]の設定は使いません。
///
/// ピクセルシェーダー(ジオメトリシェーダーを使うなら、ジオメトリシェーダー)では、次の順序の入力で値を読みます。
/// 使わない値は、後ろのものから省けます。
///
/// ```hlsl
/// struct Input
/// {
///     float4 Position   : SV_POSITION;
///     float4 Diffuse    : COLOR0;    // diffuse(赤、緑、青、アルファの順。0.0から1.0)
///     float4 Specular   : COLOR1;    // specular(同じ)。Vertex2dの頂点では、この行を除く
///     float2 TexCoords0 : TEXCOORD0; // uv
///     float2 TexCoords1 : TEXCOORD1; // sub_uv。Vertex2dの頂点では0.0
/// };
/// ```
///
/// # 3D描画
///
/// 名前に`3d`が付く関数は、[`Vertex3dShader`]か[`Vertex3d`]の頂点を、[`Dx::set_use_vertex_shader`]で設定した頂点シェーダーに、
/// 変換や検査をせずに渡します。入力の書き方は、[`Vertex3dShader`]の説明にあります。[`Vertex3d`]の頂点には、
/// `POSITION1`、`TANGENT0`、`BINORMAL0`がなく、`TEXCOORD1`は0.0になります。
///
/// 頂点シェーダーを設定していなければ、ライブラリのものを使います。座標を、[`Dx::set_transform_to_world`]の行列とカメラで
/// 変換し、テクスチャの座標を、[`Dx::set_texture_address_transform`]などの設定で変換します。次のシェーダーでは、次の順序の入力で
/// 値を読みます。鏡面反射光の色と、法線などは渡しません。
///
/// ```hlsl
/// struct Input
/// {
///     float4 Position   : SV_POSITION;
///     float4 Diffuse    : COLOR0;    // diffuse(赤、緑、青、アルファの順。0.0から1.0)
///     float2 TexCoords0 : TEXCOORD0; // uv
///     float2 TexCoords1 : TEXCOORD1; // sub_uv
/// };
/// ```
///
/// 頂点の座標は[`f32`]なので、原点から遠い座標では、位置がずれます。原点の近くの座標を渡し、行列で動かすと、ずれません。
///
/// # ライブラリの定数
///
/// 利用者のシェーダーは、[`Dx::set_shader_constant_buffer`]で設定していない番号で、行列、ライト、マテリアル、フォグなどの
/// ライブラリの設定を読めます。頂点シェーダーではb0からb3、ピクセルシェーダーではb0からb2で、並びは、DxLibの
/// `DxShader_VS_D3D11.h`と`DxShader_PS_D3D11.h`などと同じです。[`Dx::set_use_model_orig_shader`]で説明するように、
/// `LocalWorldMatrix`は、座標をビュー座標に変換する行列です。ボーンの行列(b3)は、すべて0です。
///
/// [`Dx::set_use_shadow_map`]を設定していれば、画像を設定していない8番から10番で、シャドウマップを読めます。
///
/// # 描画の例
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx, graph: &dxrust::Graph) -> Result<(), dxrust::Error> {
/// use dxrust::{ColorU8, PrimitiveType, Vector, Vertex2dShader};
///
/// let vertex = |x, y| Vertex2dShader {
///     position: Vector::new(x, y, 0.0),
///     rhw: 1.0,
///     uv: (x / 640.0, y / 480.0),
///     sub_uv: (0.0, 0.0),
///     diffuse: ColorU8::new(255, 255, 255, 255),
///     specular: ColorU8::new(0, 0, 0, 0),
/// };
/// let vertices = [vertex(0.0, 0.0), vertex(640.0, 0.0), vertex(0.0, 480.0), vertex(640.0, 480.0)];
///
/// let shader = dx.load_pixel_shader("Sepia.pso")?;
/// dx.set_use_pixel_shader(Some(&shader))?;
/// dx.set_use_texture_to_shader(0, Some(graph))?;
/// dx.draw_primitive_2d_to_shader(&vertices, PrimitiveType::TriangleStrip)?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// - 頂点か番号の数が、図形を作れる数でないとき: [`CoreError::InvalidArgument`]。条件は[`Dx::draw_primitive_3d`]と同じです。
/// - 番号が、頂点の数以上のとき: [`CoreError::InvalidArgument`]。図形を切る番号は除きます。
/// - 最後の頂点の番号が[`Dx::max_vertex_index`]を、図形の数が[`Dx::max_primitive_count`]を超えるときなど、GPUが扱えない数のとき:
///   [`CoreError::InvalidArgument`]
/// - デバイスの機能レベルが10.0未満で、番号で図形を切るときと、番号で[`PrimitiveType::PointList`]を描くとき:
///   [`GraphicsError::UnsupportedFeatureLevel`]
/// - 2D描画で、頂点の座標が無限大か非数のとき、Z値が0から1の範囲の外のとき、`rhw`が正でないか、極端な値のとき:
///   [`CoreError::InvalidArgument`]
/// - 3D描画で、頂点シェーダーを設定していないときに、カメラから見た頂点の位置が、`f32`で表せる範囲を超えることがあるとき:
///   [`CoreError::InvalidArgument`]。すべての頂点の、座標の絶対値の最大から判断します。
/// - ピクセルシェーダーを設定していないとき: [`CoreError::InvalidArgument`]
/// - 3D描画で、頂点シェーダーが、頂点にない値を読むとき: [`GraphicsError::VertexLayoutMismatch`]
/// - 描画先にしている画像を、[`Dx::set_use_texture_to_shader`]で設定しているとき: [`GraphicsError::DrawScreenInUse`]
/// - 描画先の組み合わせを使えないとき: [`GraphicsError::RenderTargetMismatch`]
/// - シャドウマップに描いている間([`Dx::shadow_map_draw`])に呼んだとき: [`GraphicsError::ShadowMapDrawing`]
/// - 描画を使わない設定のときと、描画に失敗したとき: [`Error::Graphics`]
impl Dx {
    /// 三角形を描きます。`DrawPolygon2DToShader`と`DrawPolygon2DToShader2`に当たります。
    #[doc(alias = "DrawPolygon2DToShader2")]
    pub fn draw_polygon_2d_to_shader<V: ShaderVertex2d>(
        &self,
        vertices: &[V],
    ) -> Result<(), Error> {
        self.draw_primitive_2d_to_shader(vertices, PrimitiveType::TriangleList)
    }

    /// `primitive_type`の図形を描きます。`DrawPrimitive2DToShader`と`DrawPrimitive2DToShader2`に当たります。
    #[doc(alias = "DrawPrimitive2DToShader2")]
    pub fn draw_primitive_2d_to_shader<V: ShaderVertex2d>(
        &self,
        vertices: &[V],
        primitive_type: PrimitiveType,
    ) -> Result<(), Error> {
        self.draw_shader_vertices_2d(vertices, None::<&[u16]>, primitive_type)
    }

    /// 頂点を番号で指定して、三角形を描きます。`DrawPolygonIndexed2DToShader`、`DrawPolygon32bitIndexed2DToShader`と、
    /// それぞれの名前の最後に`2`が付く関数に当たります。
    #[doc(alias = "DrawPolygon32bitIndexed2DToShader")]
    #[doc(alias = "DrawPolygonIndexed2DToShader2")]
    #[doc(alias = "DrawPolygon32bitIndexed2DToShader2")]
    pub fn draw_polygon_indexed_2d_to_shader<V: ShaderVertex2d, I: BufferIndex>(
        &self,
        vertices: &[V],
        indices: &[I],
    ) -> Result<(), Error> {
        self.draw_primitive_indexed_2d_to_shader(vertices, indices, PrimitiveType::TriangleList)
    }

    /// 頂点を番号で指定して、`primitive_type`の図形を描きます。`DrawPrimitiveIndexed2DToShader`、
    /// `DrawPrimitive32bitIndexed2DToShader`と、それぞれの名前の最後に`2`が付く関数に当たります。
    #[doc(alias = "DrawPrimitive32bitIndexed2DToShader")]
    #[doc(alias = "DrawPrimitiveIndexed2DToShader2")]
    #[doc(alias = "DrawPrimitive32bitIndexed2DToShader2")]
    pub fn draw_primitive_indexed_2d_to_shader<V: ShaderVertex2d, I: BufferIndex>(
        &self,
        vertices: &[V],
        indices: &[I],
        primitive_type: PrimitiveType,
    ) -> Result<(), Error> {
        self.draw_shader_vertices_2d(vertices, Some(indices), primitive_type)
    }

    /// 三角形を描きます。`DrawPolygon3DToShader`と`DrawPolygon3DToShader2`に当たります。
    #[doc(alias = "DrawPolygon3DToShader2")]
    pub fn draw_polygon_3d_to_shader<V: ShaderVertex3d>(
        &self,
        vertices: &[V],
    ) -> Result<(), Error> {
        self.draw_primitive_3d_to_shader(vertices, PrimitiveType::TriangleList)
    }

    /// `primitive_type`の図形を描きます。`DrawPrimitive3DToShader`と`DrawPrimitive3DToShader2`に当たります。
    #[doc(alias = "DrawPrimitive3DToShader2")]
    pub fn draw_primitive_3d_to_shader<V: ShaderVertex3d>(
        &self,
        vertices: &[V],
        primitive_type: PrimitiveType,
    ) -> Result<(), Error> {
        self.draw_shader_vertices_3d(vertices, None::<&[u16]>, primitive_type)
    }

    /// 頂点を番号で指定して、三角形を描きます。`DrawPolygonIndexed3DToShader`、`DrawPolygon32bitIndexed3DToShader`と、
    /// それぞれの名前の最後に`2`が付く関数に当たります。
    #[doc(alias = "DrawPolygon32bitIndexed3DToShader")]
    #[doc(alias = "DrawPolygonIndexed3DToShader2")]
    #[doc(alias = "DrawPolygon32bitIndexed3DToShader2")]
    pub fn draw_polygon_indexed_3d_to_shader<V: ShaderVertex3d, I: BufferIndex>(
        &self,
        vertices: &[V],
        indices: &[I],
    ) -> Result<(), Error> {
        self.draw_primitive_indexed_3d_to_shader(vertices, indices, PrimitiveType::TriangleList)
    }

    /// 頂点を番号で指定して、`primitive_type`の図形を描きます。`DrawPrimitiveIndexed3DToShader`、
    /// `DrawPrimitive32bitIndexed3DToShader`と、それぞれの名前の最後に`2`が付く関数に当たります。
    #[doc(alias = "DrawPrimitive32bitIndexed3DToShader")]
    #[doc(alias = "DrawPrimitiveIndexed3DToShader2")]
    #[doc(alias = "DrawPrimitive32bitIndexed3DToShader2")]
    pub fn draw_primitive_indexed_3d_to_shader<V: ShaderVertex3d, I: BufferIndex>(
        &self,
        vertices: &[V],
        indices: &[I],
        primitive_type: PrimitiveType,
    ) -> Result<(), Error> {
        self.draw_shader_vertices_3d(vertices, Some(indices), primitive_type)
    }

    /// 画像を、カメラの方を向く板として描きます。`DrawBillboard3DToShader`に当たります。
    ///
    /// 板の位置は、[`Dx::draw_billboard_3d`]と同じです。`graph`は、この描画だけで、シェーダーの0番(`t0`)の画像になります。
    /// [`Dx::set_use_texture_to_shader`]の0番の設定は、使わず、変えません。
    ///
    /// 頂点は、[`Vertex3dShader`]として渡します。`position`は[`Dx::set_transform_to_world`]の行列で変換する前の座標、`uv`は画像の範囲、
    /// `diffuse`は[`Dx::set_draw_bright`]の輝度と、[`Dx::set_draw_blend_mode`]の`param`になります。
    /// `param`は、[`BlendMode::NoBlend`](crate::BlendMode::NoBlend)では255とみなします。ほかの値は0です。
    ///
    /// # Errors
    ///
    /// ほかの3D描画の関数のエラーに加えて、次のエラーがあります。
    ///
    /// - 座標、大きさ、角度などが無限大か非数のときと、頂点の座標が`f32`で表せる範囲を超えるとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    /// - `graph`が描画先のとき: [`GraphicsError::DrawScreenInUse`]
    #[doc(alias = "DrawBillboard3DToShader")]
    pub fn draw_billboard_3d_to_shader(
        &self,
        position: Vector,
        style: &BillboardStyle,
        graph: &Graph,
    ) -> Result<(), Error> {
        self.enter();
        let position = check_position("position", position)?;
        let board = style.board(self.graph_size_f(graph)?)?;
        let painter = self.polygon_painter(Some(graph))?;
        let diffuse = painter.setting.diffuse_color();
        let corners = painter.board_vertices(position, &board);
        let vertices = BOARD_INDICES.map(|i| {
            let (position, [u, v]) = corners[i];
            Vertex3dShader {
                position: position.to_f32(),
                uv: (u, v),
                diffuse,
                ..Default::default()
            }
        });
        let name = "position, style";
        let extent = position_extent(vertices.iter().map(|vertex| vertex.position));
        if !extent.is_finite() {
            let reason = "画像の位置が、f32で表せる範囲を超えています";
            return Err(CoreError::invalid_argument(name, reason).into());
        }
        self.draw_shader_vertices(
            &vertices,
            None::<&[u16]>,
            PrimitiveType::TriangleList,
            Some(graph),
            (name, &|| extent),
        )
    }
}

/// 三角形ごとに並ぶ頂点の接線と従法線を、テクスチャの座標の向きから計算します。
/// `CalcPolygonBinormalAndTangentsToShader`に当たります。
///
/// `vertices`の3つの頂点ごとに計算し、[`Vertex3dShader::tangent`]と[`Vertex3dShader::binormal`]を書き換えます。
/// 結果は、[`calc_polygon_indexed_binormal_and_tangents_to_shader`]に、番号を順に渡したときと同じです。
///
/// # Errors
///
/// 頂点の数が3の倍数でなければ、[`CoreError::InvalidArgument`]を返します。
#[doc(alias = "CalcPolygonBinormalAndTangentsToShader")]
pub fn calc_polygon_binormal_and_tangents_to_shader(
    vertices: &mut [Vertex3dShader],
) -> Result<(), CoreError> {
    if !PrimitiveType::TriangleList.accepts(vertices.len()) {
        let reason = "3の倍数の数にしてください";
        return Err(CoreError::invalid_argument("vertices", reason));
    }
    calc_tangents(vertices, 0..vertices.len());
    Ok(())
}

/// 番号で指定した三角形の頂点の接線と従法線を、テクスチャの座標の向きから計算します。
/// `CalcPolygonIndexedBinormalAndTangentsToShader`と`CalcPolygon32bitIndexedBinormalAndTangentsToShader`に当たります。
///
/// `indices`の3つの番号ごとの三角形から計算し、使われている頂点の[`Vertex3dShader::tangent`]と
/// [`Vertex3dShader::binormal`]を書き換えます。使われていない頂点は変えません。
///
/// 接線は`uv`のUが増える向き、従法線は、接線に垂直な向きのうち、Vが増える向きに最も近い向きです。長さは1です。
/// 複数の三角形が使う頂点では、それぞれの向きを足してから、長さを1にします。
/// テクスチャの座標の面積が0の三角形は除きます。向きが決まらない頂点では、[`Vertex3dShader::normal`]に垂直な2つの向きにします。
///
/// ```
/// # fn main() -> Result<(), dxrust::CoreError> {
/// use dxrust::{Vector, Vertex3dShader, calc_polygon_indexed_binormal_and_tangents_to_shader};
///
/// let vertex = |x, y| Vertex3dShader {
///     position: Vector::new(x, y, 0.0),
///     normal: Vector::new(0.0, 0.0, -1.0),
///     uv: (x, 1.0 - y),
///     ..Default::default()
/// };
/// let mut vertices = [vertex(0.0, 1.0), vertex(1.0, 1.0), vertex(0.0, 0.0), vertex(1.0, 0.0)];
/// let indices = [0_u16, 1, 2, 3, 2, 1];
/// calc_polygon_indexed_binormal_and_tangents_to_shader(&mut vertices, &indices)?;
/// assert_eq!(vertices[0].tangent, Vector::new(1.0, 0.0, 0.0));
/// assert_eq!(vertices[0].binormal, Vector::new(0.0, -1.0, 0.0));
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// 失敗したときは、頂点を変えません。
///
/// - 番号の数が3の倍数でないとき: [`CoreError::InvalidArgument`]
/// - 番号が、頂点の数以上のとき: [`CoreError::InvalidArgument`]
#[doc(alias = "CalcPolygonIndexedBinormalAndTangentsToShader")]
#[doc(alias = "CalcPolygon32bitIndexedBinormalAndTangentsToShader")]
pub fn calc_polygon_indexed_binormal_and_tangents_to_shader<I: BufferIndex>(
    vertices: &mut [Vertex3dShader],
    indices: &[I],
) -> Result<(), CoreError> {
    if !PrimitiveType::TriangleList.accepts(indices.len()) {
        let reason = "3の倍数の数にしてください";
        return Err(CoreError::invalid_argument("indices", reason));
    }
    let indices = indices.iter().map(|&index| -> u32 { index.into() });
    let indices = indices.map(|index| index as usize);
    if !indices.clone().all(|index| index < vertices.len()) {
        let reason = "頂点の数より小さい番号にしてください";
        return Err(CoreError::invalid_argument("indices", reason));
    }
    calc_tangents(vertices, indices);
    Ok(())
}

/// `indices`は、3の倍数個の、頂点の数より小さい番号。
fn calc_tangents(vertices: &mut [Vertex3dShader], indices: impl Iterator<Item = usize>) {
    // 三角形が使わない頂点は`None`。
    let mut sums: Vec<Option<[VectorD; 2]>> = vec![None; vertices.len()];
    let indices: Vec<_> = indices.collect();
    for face in indices.as_chunks::<3>().0 {
        let corners = face.map(|index| vertices[index]);
        let tangents = face_tangents(
            corners.map(|vertex| vertex.position),
            corners.map(|vertex| [vertex.uv.0, vertex.uv.1]),
        );
        for &index in face {
            let sum = sums[index].get_or_insert_default();
            if let Some([tangent, binormal]) = tangents {
                sum[0] += tangent;
                sum[1] += binormal;
            }
        }
    }
    for (vertex, sum) in vertices.iter_mut().zip(sums) {
        if let Some(sum) = sum {
            [vertex.tangent, vertex.binormal] = orthonormal_tangents(sum, vertex.normal);
        }
    }
}
