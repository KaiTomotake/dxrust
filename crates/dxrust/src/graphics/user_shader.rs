//! 利用者のシェーダーの読み込みと、シェーダーを使う描画の設定。

use std::{cell::RefCell, collections::HashMap, fmt, path::Path, rc::Rc};

use dxrust_core::{Error as CoreError, math::MatrixD};
use dxrust_model::AlphaTest;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_COMMONSHADER_CONSTANT_BUFFER_API_SLOT_COUNT,
    ID3D11GeometryShader,
    ID3D11InputLayout,
    ID3D11PixelShader,
    ID3D11RenderTargetView,
    ID3D11ShaderResourceView,
    ID3D11VertexShader,
};

use super::{
    Graphics,
    batch::{ConstantBuffers, Geometry, ShaderOutput, ShaderSet, create_pixel_shader},
    constant_buffer::ShaderConstantBuffer,
    depth_fog::STAGE_NUM,
    device::{Device, DeviceCell, FeatureLevel},
    graph::Graph,
    lighting::Surface,
    model::LINEAR_CLAMP,
    shader::{Stage, compile},
    shader_code::ShaderCode,
    shader_constants::{ShaderConstants, ShaderInput},
    shadow_map::SLOT_NUM,
    state::{DrawSetting, DrawState, SamplerKey},
    to_compare_function,
    transform::{from_matrix_2d, rows_fit, view_rows},
    vertex_buffer::VertexLayout,
};
use crate::{
    AsyncLoad,
    AsyncLoadTask,
    Dx,
    Error,
    GraphicsError,
    app::Inner,
    error::{OsResultExt as _, required},
    handle::{Handle, HandleType, Resource},
    loader::Loader,
};

/// 利用者のシェーダーに渡すシャドウマップの、最初の番号。原典と同じ番号。
const SHADOW_MAP_TEXTURE_SLOT: usize = 8;

/// 1つのシェーダーで同時に使える定数バッファの数。
pub(super) const CONSTANT_BUFFER_SLOT_NUM: usize =
    D3D11_COMMONSHADER_CONSTANT_BUFFER_API_SLOT_COUNT as usize;

/// 利用者のシェーダーの種類です。DxLibの`DX_SHADERTYPE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ShaderType {
    /// 頂点シェーダー。
    #[doc(alias = "DX_SHADERTYPE_VERTEX")]
    Vertex,
    /// ジオメトリシェーダー。
    #[doc(alias = "DX_SHADERTYPE_GEOMETRY")]
    Geometry,
    /// ピクセルシェーダー。
    #[doc(alias = "DX_SHADERTYPE_PIXEL")]
    Pixel,
}

/// HLSLのシェーダーモデルです。新しいものほど大きい値になります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ShaderModel {
    /// シェーダーモデル2.0。`vs_4_0_level_9_1`のように、機能レベル9向けにコンパイルしたシェーダーが動きます。
    Model2_0,
    /// シェーダーモデル4.0。
    Model4_0,
    /// シェーダーモデル4.1。
    Model4_1,
    /// シェーダーモデル5.0。
    Model5_0,
}

impl ShaderType {
    /// 定数バッファを渡せる、すべての種類。
    const ALL: [Self; 3] = [Self::Vertex, Self::Geometry, Self::Pixel];

    /// `ALL`の中の位置。
    fn index(self) -> usize {
        match self {
            Self::Vertex => 0,
            Self::Geometry => 1,
            Self::Pixel => 2,
        }
    }
}

impl ShaderModel {
    /// `level`のデバイスで使える、最も新しいもの。
    fn newest(level: FeatureLevel) -> Self {
        use FeatureLevel::*;
        match level {
            Level9_1 | Level9_2 | Level9_3 => Self::Model2_0,
            Level10_0 => Self::Model4_0,
            Level10_1 => Self::Model4_1,
            Level11_0 | Level11_1 => Self::Model5_0,
        }
    }
}

/// 種類ごとのシェーダーの資源。
pub(super) struct ShaderResource<T> {
    shader: DeviceCell<T>,
    /// コンパイルしたシェーダーのデータ。デバイスを作り直したときに、`shader`を作り直すために使う。
    code: Box<[u8]>,
}

/// 利用者のシェーダーの種類ごとの処理。
pub(super) trait UserShader: Clone + Sized + 'static {
    const SHADER_TYPE: ShaderType;

    /// コンパイルしたシェーダーのデータから作る。
    fn create(device: &Device, code: &[u8]) -> Result<Self, GraphicsError>;
}

impl UserShader for Rc<VertexShaderCode> {
    const SHADER_TYPE: ShaderType = ShaderType::Vertex;

    fn create(device: &Device, code: &[u8]) -> Result<Self, GraphicsError> {
        Ok(Self::new(VertexShaderCode::new(device, code)?))
    }
}

impl UserShader for ID3D11GeometryShader {
    const SHADER_TYPE: ShaderType = ShaderType::Geometry;

    fn create(device: &Device, code: &[u8]) -> Result<Self, GraphicsError> {
        let mut shader = None;
        // SAFETY: `code`は、呼び出しの間有効である。内容は、Direct3D 11が検査する。`shader`は書き込み可能である。
        unsafe {
            device
                .device
                .CreateGeometryShader(code, None, Some(&mut shader))
        }
        .os("CreateGeometryShader")?;
        Ok(required(shader, "CreateGeometryShader")?)
    }
}

impl UserShader for ID3D11PixelShader {
    const SHADER_TYPE: ShaderType = ShaderType::Pixel;

    fn create(device: &Device, code: &[u8]) -> Result<Self, GraphicsError> {
        create_pixel_shader(device, code)
    }
}

impl<T: UserShader> ShaderResource<T> {
    /// 機能レベルが`level`のデバイスで使えるシェーダーかを調べる。
    fn check(level: FeatureLevel, code: &[u8]) -> Result<(), GraphicsError> {
        check_code(level, ShaderCode::parse(code)?, T::SHADER_TYPE)
    }

    /// `device`で使えるシェーダーかを調べてから作る。
    fn new(device: &Device, code: &[u8]) -> Result<Self, GraphicsError> {
        Self::check(device.feature_level, code)?;
        Ok(Self {
            shader: T::create(device, code)?.into(),
            code: code.into(),
        })
    }
}

/// 頂点シェーダーと、頂点のデータの並びを作るためのデータ。
pub(super) struct VertexShaderCode {
    shader: ID3D11VertexShader,
    code: Box<[u8]>,
    /// 頂点の種類ごとの入力レイアウト。最初に使うときに作る。
    layouts: RefCell<HashMap<VertexLayout, ID3D11InputLayout>>,
}

impl VertexShaderCode {
    /// コンパイルした頂点シェーダーのデータから作る。
    fn new(device: &Device, code: &[u8]) -> Result<Self, GraphicsError> {
        let mut shader = None;
        // SAFETY: `code`は、呼び出しの間有効である。内容は、Direct3D 11が検査する。`shader`は書き込み可能である。
        unsafe {
            device
                .device
                .CreateVertexShader(code, None, Some(&mut shader))
        }
        .os("CreateVertexShader")?;
        Ok(Self {
            shader: required(shader, "CreateVertexShader")?,
            code: code.into(),
            layouts: RefCell::default(),
        })
    }

    /// `layout`の頂点を、このシェーダーに渡すための入力レイアウトを返す。
    fn input_layout(
        &self,
        device: &Device,
        layout: VertexLayout,
    ) -> Result<ID3D11InputLayout, GraphicsError> {
        if let Some(layout) = self.layouts.borrow().get(&layout) {
            return Ok(layout.clone());
        }
        let created = layout.create(device, &self.code)?;
        self.layouts.borrow_mut().insert(layout, created.clone());
        Ok(created)
    }
}

/// ライブラリの頂点シェーダー。`user_vertex.hlsl`で定義する名前で区別する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum DefaultVertexShader {
    /// [`Vertex2d`](super::Vertex2d)を受け取る。
    Vertex2d,
    /// [`Vertex2dShader`](super::Vertex2dShader)を受け取る。
    Vertex2dShader,
    /// [`Vertex3d`](super::Vertex3d)か[`Vertex3dShader`](super::Vertex3dShader)を受け取る。
    Vertex3d,
}

impl DefaultVertexShader {
    #[cfg(feature = "testing")]
    pub(super) const ALL: [Self; 3] = [Self::Vertex2d, Self::Vertex2dShader, Self::Vertex3d];

    pub(super) fn compile(self, level: FeatureLevel) -> Result<Vec<u8>, GraphicsError> {
        let define = match self {
            Self::Vertex2d => "",
            Self::Vertex2dShader => "#define SPECULAR\n",
            Self::Vertex3d => "#define DRAW_3D\n",
        };
        let source = [define, include_str!("../../shaders/user_vertex.hlsl")].concat();
        compile(&source, Stage::Vertex, level)
    }
}

/// 作ったライブラリの頂点シェーダー。
#[derive(Default)]
pub(super) struct DefaultVertexShaders(RefCell<HashMap<DefaultVertexShader, Rc<VertexShaderCode>>>);

impl DefaultVertexShaders {
    fn get(
        &self,
        device: &Device,
        key: DefaultVertexShader,
    ) -> Result<Rc<VertexShaderCode>, GraphicsError> {
        if let Some(shader) = self.0.borrow().get(&key) {
            return Ok(Rc::clone(shader));
        }
        let code = key.compile(device.feature_level)?;
        let shader = Rc::new(VertexShaderCode::new(device, &code)?);
        self.0.borrow_mut().insert(key, Rc::clone(&shader));
        Ok(shader)
    }
}

impl<T: UserShader> Resource for ShaderResource<T> {
    const HANDLE_TYPE: Option<HandleType> = Some(HandleType::Shader);

    fn dump_info(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match T::SHADER_TYPE {
            ShaderType::Vertex => "頂点シェーダー",
            ShaderType::Geometry => "ジオメトリシェーダー",
            ShaderType::Pixel => "ピクセルシェーダー",
        })
    }

    fn release_device(&self) {
        self.shader.clear();
    }

    fn restore_device(&self, graphics: &Graphics) -> Result<(), Error> {
        // デバイスの機能レベルが変わっていることがあるため、もう一度調べる。
        let restored = Self::new(&graphics.device, &self.code)?;
        self.shader.set(restored.shader.get()?);
        Ok(())
    }
}

macro_rules! shader_handle {
    ($(#[$meta:meta])* $name:ident, $shader:ty) => {
        $(#[$meta])*
        ///
        /// 複製すると、同じシェーダーを共有します。すべての複製を破棄すると、シェーダーを解放します。
        /// `DeleteShader`と`InitShader`に当たる関数はありません。使うように設定したシェーダーは、設定を変えるまで残ります。
        #[derive(Clone)]
        #[doc(alias = "DeleteShader")]
        #[doc(alias = "InitShader")]
        pub struct $name(Handle<ShaderResource<$shader>>);

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        }
    };
}

shader_handle! {
    /// 頂点シェーダーです。[`Dx::load_vertex_shader`]か[`Dx::load_vertex_shader_from_mem`]で読み込みます。
    VertexShader, Rc<VertexShaderCode>
}

shader_handle! {
    /// ジオメトリシェーダーです。[`Dx::load_geometry_shader`]か[`Dx::load_geometry_shader_from_mem`]で読み込みます。
    GeometryShader, ID3D11GeometryShader
}

shader_handle! {
    /// ピクセルシェーダーです。[`Dx::load_pixel_shader`]か[`Dx::load_pixel_shader_from_mem`]で読み込みます。
    PixelShader, ID3D11PixelShader
}

/// 利用者のシェーダーを使う描画の設定。
#[derive(Default)]
pub(super) struct UserShaderSetting {
    vertex: Option<VertexShader>,
    geometry: Option<GeometryShader>,
    pixel: Option<PixelShader>,
    textures: [Option<Graph>; STAGE_NUM],
    /// `ShaderType::ALL`の順。
    constant_buffers:
        [[Option<ShaderConstantBuffer>; CONSTANT_BUFFER_SLOT_NUM]; ShaderType::ALL.len()],
}

impl UserShaderSetting {
    /// 捨てた画像を外す。
    pub(super) fn remove_deleted_graphs(&mut self) -> impl Iterator<Item = Graph> {
        (self.textures.iter_mut()).filter_map(|texture| texture.take_if(|graph| graph.is_deleted()))
    }
}

/// `setting`の値を替える。前の値の破棄は、借用を終えてから行う。
fn replace<T>(
    setting: &RefCell<UserShaderSetting>,
    field: impl FnOnce(&mut UserShaderSetting) -> &mut T,
    value: T,
) {
    let old = std::mem::replace(field(&mut setting.borrow_mut()), value);
    drop(old);
}

/// `expected`の種類で、機能レベルが`level`のデバイスで使えるシェーダーかを調べる。
fn check_code(
    level: FeatureLevel,
    ShaderCode {
        shader_type: actual,
        required_level,
    }: ShaderCode,
    expected: ShaderType,
) -> Result<(), GraphicsError> {
    if actual != expected {
        return Err(GraphicsError::ShaderTypeMismatch { expected, actual });
    }
    let required = match expected {
        ShaderType::Geometry => required_level.max(FeatureLevel::Level10_0),
        ShaderType::Vertex | ShaderType::Pixel => required_level,
    };
    if level < required {
        return Err(GraphicsError::UnsupportedFeatureLevel { required });
    }
    Ok(())
}

/// 利用者のシェーダーで描くときに、利用者が設定していない番号で使うもの。
#[derive(Default)]
pub(super) struct ShaderDefaults {
    /// 画像と、その読み方。
    pub(super) textures: [Option<(ID3D11ShaderResourceView, SamplerKey)>; STAGE_NUM],
    /// 頂点、ジオメトリ、ピクセルシェーダーの順。
    pub(super) constant_buffers: [ConstantBuffers; ShaderType::ALL.len()],
}

impl ShaderDefaults {
    /// シャドウマップを、ライブラリの定数と対応する番号に入れる。
    pub(super) fn set_shadow_maps(&mut self, maps: &[Option<ID3D11ShaderResourceView>; SLOT_NUM]) {
        for (slot, map) in self.textures[SHADOW_MAP_TEXTURE_SLOT..]
            .iter_mut()
            .zip(maps)
        {
            *slot = map.clone().map(|map| (map, LINEAR_CLAMP));
        }
    }
}

/// 描くのに使うシェーダー。
struct UsedShaders {
    vertex: ID3D11VertexShader,
    input_layout: Option<ID3D11InputLayout>,
    pixel: ID3D11PixelShader,
    /// `vertex`がライブラリのものか。
    is_default_vertex: bool,
}

impl UserShaderSetting {
    /// 描くのに必要なシェーダーと、`layout`の並びの入力レイアウトを返す。
    fn shaders(
        &self,
        graphics: &Graphics,
        layout: Option<VertexLayout>,
    ) -> Result<UsedShaders, Error> {
        let device = &graphics.device;
        let default_vertex = self.default_vertex(layout);
        let vertex = match (default_vertex, &self.vertex) {
            (Some(shader), _) => graphics.default_vertex_shaders.get(device, shader)?,
            (None, Some(vertex)) => vertex.0.resource().shader.get()?,
            (None, None) => {
                let reason = "頂点シェーダーを設定してください";
                return Err(CoreError::invalid_argument("shader", reason).into());
            }
        };
        let Some(pixel) = &self.pixel else {
            let reason = "ピクセルシェーダーを設定してください";
            return Err(CoreError::invalid_argument("shader", reason).into());
        };
        Ok(UsedShaders {
            vertex: vertex.shader.clone(),
            input_layout: layout
                .map(|layout| vertex.input_layout(device, layout))
                .transpose()?,
            pixel: pixel.0.resource().shader.get()?,
            is_default_vertex: default_vertex.is_some(),
        })
    }

    /// `layout`の頂点を描くのに使う、ライブラリの頂点シェーダー。利用者のものを使うか、使えるものがなければ`None`。
    fn default_vertex(&self, layout: Option<VertexLayout>) -> Option<DefaultVertexShader> {
        match layout? {
            // 2Dの頂点は変換済みなので、利用者の頂点シェーダーを使わない。
            VertexLayout::Vertex2d => Some(DefaultVertexShader::Vertex2d),
            VertexLayout::Vertex2dShader => Some(DefaultVertexShader::Vertex2dShader),
            VertexLayout::Vertex3d | VertexLayout::Vertex3dShader => {
                (self.vertex.is_none()).then_some(DefaultVertexShader::Vertex3d)
            }
            VertexLayout::Model(_) => None,
        }
    }
}

impl Graphics {
    /// 設定したシェーダーで、`layout`の並びの頂点を、現在の描画先に描けるかを確かめる。
    pub(super) fn check_user_shader(&self, layout: VertexLayout) -> Result<(), Error> {
        let user = self.user_shader.borrow();
        user.shaders(self, Some(layout))?;
        for graph in user.textures.iter().flatten() {
            self.check_not_draw_screen(&graph.resource().texture)?;
        }
        self.shader_target_views(&self.screen()?)?;
        Ok(())
    }

    /// 利用者のシェーダーで、`draw`の図形を描く。
    ///
    /// `state`の`sampler`は使わない。利用者が設定した画像は、`setting`のテクスチャアドレスモードと、拡大の方法で読む。
    /// `masked_view`は、`with_mask`の中で呼ぶときの、渡されたビュー。先に`render_vertex`を呼んでおく。
    pub(super) fn draw_with_user_shader(
        &self,
        setting: &DrawSetting,
        state: &DrawState,
        draw: &ShaderDraw<'_>,
        defaults: &ShaderDefaults,
        masked_view: Option<&ID3D11RenderTargetView>,
    ) -> Result<(), Error> {
        let user = self.user_shader.borrow();
        let used = user.shaders(self, draw.layout)?;
        let sampler = setting.graph_state(None, true).sampler;
        let mut textures = [const { None }; STAGE_NUM];
        let mut samplers =
            (setting.depth_fog.texture_address).map(|address| SamplerKey { address, ..sampler });
        let slots = textures.iter_mut().zip(&mut samplers);
        for (index, ((view, sampler), (graph, default))) in slots
            .zip(user.textures.iter().zip(&defaults.textures))
            .enumerate()
        {
            let graph = (draw.texture.filter(|_| index == 0)).or(graph.as_ref());
            if let Some(graph) = graph {
                let texture = &graph.resource().texture;
                self.check_not_draw_screen(texture)?;
                *view = Some(texture.gpu()?.view.clone());
            } else if let Some((default, key)) = default {
                *view = Some(default.clone());
                *sampler = *key;
            }
        }
        let mut constant_buffers = defaults.constant_buffers.clone();
        for shader_type in ShaderType::ALL {
            let index = shader_type.index();
            // ライブラリの頂点シェーダーは、ライブラリの定数だけを読む。
            if used.is_default_vertex && shader_type == ShaderType::Vertex {
                continue;
            }
            let slots = constant_buffers[index].iter_mut();
            for (slot, buffer) in slots.zip(&user.constant_buffers[index]) {
                if let Some(buffer) = buffer {
                    *slot = Some(buffer.resource().buffer.get()?);
                }
            }
        }
        let geometry = (user.geometry.as_ref())
            .map(|shader| shader.0.resource().shader.get())
            .transpose()?;

        let screen = self.screen()?;
        if masked_view.is_none() {
            self.check_mask_graph()?;
        }
        let target_views = self.shader_target_views(&screen)?;
        let z_buffer = state.depth.and_then(|_| self.z_buffer());
        let size = screen.size();
        let shaders = ShaderSet {
            vertex: &used.vertex,
            input_layout: used.input_layout,
            geometry: geometry.as_ref(),
            pixel: &used.pixel,
            constant_buffers,
            textures,
            samplers,
        };
        // 2つ目以降の描画先には、マスクを使わない。
        let draw_to = |target_view: &ID3D11RenderTargetView| {
            let mut target_views = target_views.clone();
            target_views[0] = Some(target_view.clone());
            let output = ShaderOutput {
                target_views,
                z_buffer: z_buffer.clone(),
                size,
            };
            self.batch
                .draw_with_shaders(&self.device, &output, state, &shaders, draw.geometry)
        };
        Ok(match masked_view {
            Some(view) => draw_to(view),
            None => self.with_mask(&|| state.area_in(size), &draw_to),
        }?)
    }
}

/// 利用者のシェーダーで描く図形。
pub(crate) struct ShaderDraw<'a> {
    pub(crate) geometry: &'a Geometry,
    /// 頂点バッファの並び。頂点バッファがなければ`None`。
    pub(crate) layout: Option<VertexLayout>,
    /// 利用者の設定の代わりに、0番で読む画像。
    pub(crate) texture: Option<&'a Graph>,
}

impl Inner {
    /// 利用者のシェーダーで、`draw`の図形を描く。
    ///
    /// ブレンドモード、カリング、描く範囲、テクスチャアドレスモード、画像の拡大の方法、Zバッファの設定に従う。
    /// `three_d`なら、3D描画用のZバッファの設定を使う。
    /// `extent`は、頂点の座標を渡した引数の名前と、座標の絶対値の最大。ライブラリの頂点シェーダーで3Dの頂点を描くときに使う。
    ///
    /// 原典の`Graphics_D3D11_DrawPreparationToShader`に当たる。
    pub(crate) fn draw_with_user_shader(
        &self,
        draw: &ShaderDraw<'_>,
        three_d: bool,
        extent: (&'static str, &dyn Fn() -> f32),
    ) -> Result<(), Error> {
        let graphics = self.graphics.get()?;
        let setting = self.graphics.draw_setting.get();
        let mut state = setting.graph_state(None, true).with_culling(&setting);
        if three_d {
            // 面の色は、利用者のシェーダーが決める。
            let surface = Surface::default();
            state = state.into_3d(&setting, &self.graphics.transform.borrow(), surface);
        }
        state.topology = draw.geometry.topology;

        let transform = self.graphics.transform.borrow().clone();
        let (local_view, projection) = if three_d {
            let rows = view_rows(&transform.world, &transform.camera.view, false);
            let shader = graphics.user_shader.borrow().default_vertex(draw.layout);
            let (name, extent) = extent;
            if shader.is_some() && !rows_fit(&rows, extent()) {
                let reason = "カメラから見た位置が、f32で表せる範囲を超えています";
                return Err(CoreError::invalid_argument(name, reason).into());
            }
            (rows, transform.projection_viewport)
        } else {
            (MatrixD::IDENTITY.m, from_matrix_2d(&setting.transform_2d))
        };
        let material = self.graphics.lights.material.get();
        let shadow = graphics.shadow(&transform.camera.inverse_view);
        let constants = ShaderConstants::new(&ShaderInput {
            setting: &setting,
            lights: &self.graphics.lights,
            transform: &transform,
            projection: &projection,
            shadow: shadow.as_ref(),
            target_size: graphics.target.borrow().screen.size(),
            reversed_z: graphics.device.reversed_z,
            material: material.param,
            use_vertex_diffuse: material.use_vertex_diffuse,
            use_vertex_specular: material.use_vertex_specular,
            uses_specular: material.use_specular,
            factor_alpha: 1.0,
            mul_alpha: false,
            alpha_test: setting.alpha_test().map(|(cmp_type, reference)| AlphaTest {
                function: to_compare_function(cmp_type),
                reference: reference.into(),
            }),
            type_params: [0.0; 3],
            add_color: state.add_color,
            outline_width: 0.0,
            texture_transform: setting.depth_fog.texture_transform,
            local_view: local_view.map(|row| row.map(|value| value as f32)),
            bones: None,
        });
        let mut defaults = ShaderDefaults {
            constant_buffers: (graphics.shader_constants).update(&graphics.device, &constants)?,
            ..Default::default()
        };
        if let Some(shadow) = &shadow {
            defaults.set_shadow_maps(&shadow.maps);
        }
        graphics.draw_with_user_shader(&setting, &state, draw, &defaults, None)
    }
}

/// 利用者のシェーダーの読み込みです。
///
/// HLSLをfxc.exeなどでコンパイルしたファイルを読み込みます。シェーダーモデル4.0から5.0向け(`vs_4_0`や`ps_5_0`など)と、
/// 機能レベル9向け(`ps_4_0_level_9_1`など)のものを使えます。HLSLのソースは読み込めません。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx, graph: &dxrust::Graph) -> Result<(), dxrust::Error> {
/// let shader = dx.load_pixel_shader("Sepia.pso")?;
/// dx.set_use_pixel_shader(Some(&shader))?;
/// dx.set_use_texture_to_shader(0, Some(graph))?;
/// # Ok(())
/// # }
/// ```
impl Dx {
    /// 使えるシェーダーモデルのうち、最も新しいものを返します。`GetValidShaderVersion`に当たります。
    ///
    /// これより古いシェーダーモデルのシェーダーも使えます。ただし、[`ShaderModel::Model2_0`]では、
    /// ジオメトリシェーダーを使えません。
    ///
    /// # Errors
    ///
    /// 描画を使わない設定のとき、[`GraphicsError::Disabled`]を返します。
    pub fn valid_shader_version(&self) -> Result<ShaderModel, Error> {
        let level = self.enter().graphics.get()?.device.feature_level;
        Ok(ShaderModel::newest(level))
    }

    /// コンパイルした頂点シェーダーのファイルを読み込みます。`LoadVertexShader`に当たります。
    ///
    /// DXアーカイブの中のファイルも読み込めます。
    ///
    /// # Errors
    ///
    /// - ファイルを読めないとき: [`Dx::file_read_fully_load`]と同じエラー
    /// - 内容を使えないとき: [`Dx::load_vertex_shader_from_mem`]と同じエラー
    #[doc(alias = "LoadVertexShaderWithStrLen")]
    pub fn load_vertex_shader(&self, path: impl AsRef<Path>) -> Result<VertexShader, Error> {
        self.enter().graphics.get()?;
        self.load_vertex_shader_from_mem(&self.file_read_fully_load(path)?)
    }

    /// コンパイルしたジオメトリシェーダーのファイルを読み込みます。`LoadGeometryShader`に当たります。
    ///
    /// DXアーカイブの中のファイルも読み込めます。
    ///
    /// # Errors
    ///
    /// - ファイルを読めないとき: [`Dx::file_read_fully_load`]と同じエラー
    /// - 内容を使えないとき: [`Dx::load_geometry_shader_from_mem`]と同じエラー
    #[doc(alias = "LoadGeometryShaderWithStrLen")]
    pub fn load_geometry_shader(&self, path: impl AsRef<Path>) -> Result<GeometryShader, Error> {
        self.enter().graphics.get()?;
        self.load_geometry_shader_from_mem(&self.file_read_fully_load(path)?)
    }

    /// コンパイルしたピクセルシェーダーのファイルを読み込みます。`LoadPixelShader`に当たります。
    ///
    /// DXアーカイブの中のファイルも読み込めます。
    ///
    /// # Errors
    ///
    /// - ファイルを読めないとき: [`Dx::file_read_fully_load`]と同じエラー
    /// - 内容を使えないとき: [`Dx::load_pixel_shader_from_mem`]と同じエラー
    #[doc(alias = "LoadPixelShaderWithStrLen")]
    pub fn load_pixel_shader(&self, path: impl AsRef<Path>) -> Result<PixelShader, Error> {
        self.enter().graphics.get()?;
        self.load_pixel_shader_from_mem(&self.file_read_fully_load(path)?)
    }

    /// コンパイルした頂点シェーダーのデータから、シェーダーを作ります。`LoadVertexShaderFromMem`に当たります。
    ///
    /// # Errors
    ///
    /// - コンパイルしたシェーダーのデータでないときと、途中で切れているとき: [`GraphicsError::InvalidShader`]
    /// - ほかの種類のシェーダーのとき: [`GraphicsError::ShaderTypeMismatch`]
    /// - シェーダーモデルが、[`Dx::valid_shader_version`]より新しいとき: [`GraphicsError::UnsupportedFeatureLevel`]
    /// - 描画を使わない設定のときと、内容が壊れているなどの理由でシェーダーを作れないとき: [`Error::Graphics`]
    pub fn load_vertex_shader_from_mem(&self, code: &[u8]) -> Result<VertexShader, Error> {
        let inner = self.enter();
        let resource = ShaderResource::new(&inner.graphics.get()?.device, code)?;
        Ok(VertexShader(Handle::new(inner, resource)))
    }

    /// コンパイルしたジオメトリシェーダーのデータから、シェーダーを作ります。`LoadGeometryShaderFromMem`に当たります。
    ///
    /// ジオメトリシェーダーを使うには、機能レベル10.0以上が必要です。
    ///
    /// # Errors
    ///
    /// [`Dx::load_vertex_shader_from_mem`]と同じです。
    pub fn load_geometry_shader_from_mem(&self, code: &[u8]) -> Result<GeometryShader, Error> {
        let inner = self.enter();
        let resource = ShaderResource::new(&inner.graphics.get()?.device, code)?;
        Ok(GeometryShader(Handle::new(inner, resource)))
    }

    /// コンパイルしたピクセルシェーダーのデータから、シェーダーを作ります。`LoadPixelShaderFromMem`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::load_vertex_shader_from_mem`]と同じです。
    pub fn load_pixel_shader_from_mem(&self, code: &[u8]) -> Result<PixelShader, Error> {
        let inner = self.enter();
        let resource = ShaderResource::new(&inner.graphics.get()?.device, code)?;
        Ok(PixelShader(Handle::new(inner, resource)))
    }
}

/// 利用者のシェーダーの読み込みです。
impl AsyncLoad<'_> {
    /// [`Dx::load_vertex_shader`]の、別のスレッドで行う版です。
    pub fn load_vertex_shader(&self, path: impl AsRef<Path>) -> AsyncLoadTask<VertexShader> {
        self.load_shader::<Rc<VertexShaderCode>, _>(path.as_ref(), Dx::load_vertex_shader_from_mem)
    }

    /// [`Dx::load_geometry_shader`]の、別のスレッドで行う版です。
    pub fn load_geometry_shader(&self, path: impl AsRef<Path>) -> AsyncLoadTask<GeometryShader> {
        self.load_shader::<ID3D11GeometryShader, _>(
            path.as_ref(),
            Dx::load_geometry_shader_from_mem,
        )
    }

    /// [`Dx::load_pixel_shader`]の、別のスレッドで行う版です。
    pub fn load_pixel_shader(&self, path: impl AsRef<Path>) -> AsyncLoadTask<PixelShader> {
        self.load_shader::<ID3D11PixelShader, _>(path.as_ref(), Dx::load_pixel_shader_from_mem)
    }

    /// [`Dx::load_vertex_shader_from_mem`]の、別のスレッドで行う版です。
    pub fn load_vertex_shader_from_mem(
        &self,
        code: impl Into<Vec<u8>>,
    ) -> AsyncLoadTask<VertexShader> {
        self.start_shader::<Rc<VertexShaderCode>, _, _>(
            code.into(),
            |_, code| Ok(code),
            Dx::load_vertex_shader_from_mem,
        )
    }

    /// [`Dx::load_geometry_shader_from_mem`]の、別のスレッドで行う版です。
    pub fn load_geometry_shader_from_mem(
        &self,
        code: impl Into<Vec<u8>>,
    ) -> AsyncLoadTask<GeometryShader> {
        self.start_shader::<ID3D11GeometryShader, _, _>(
            code.into(),
            |_, code| Ok(code),
            Dx::load_geometry_shader_from_mem,
        )
    }

    /// [`Dx::load_pixel_shader_from_mem`]の、別のスレッドで行う版です。
    pub fn load_pixel_shader_from_mem(
        &self,
        code: impl Into<Vec<u8>>,
    ) -> AsyncLoadTask<PixelShader> {
        self.start_shader::<ID3D11PixelShader, _, _>(
            code.into(),
            |_, code| Ok(code),
            Dx::load_pixel_shader_from_mem,
        )
    }

    fn load_shader<S: UserShader, T: 'static>(
        &self,
        path: &Path,
        create: fn(&Dx, &[u8]) -> Result<T, Error>,
    ) -> AsyncLoadTask<T> {
        self.start_shader::<S, _, _>(
            self.dx.async_load_path(path),
            |loader, path| loader.file_read_fully_load(&path),
            create,
        )
    }

    /// `source`から`read`でコンパイルしたシェーダーを読み、使えるかを調べてから、`create`で作る。
    fn start_shader<S: UserShader, P: Send + 'static, T: 'static>(
        &self,
        source: P,
        read: fn(&Loader, P) -> Result<Vec<u8>, Error>,
        create: fn(&Dx, &[u8]) -> Result<T, Error>,
    ) -> AsyncLoadTask<T> {
        let prepared = (self.dx.enter().graphics.get())
            .map(|graphics| (graphics.device.feature_level, source))
            .map_err(Error::from);
        self.start(
            prepared,
            move |loader, (level, source)| {
                let code = read(loader, source)?;
                ShaderResource::<S>::check(level, &code)?;
                Ok(code)
            },
            move |dx, code| create(dx, &code),
        )
    }
}

/// 利用者のシェーダーを使う描画の設定です。
///
/// 設定は、利用者のシェーダーを使う描画だけに適用されます。[`Dx::draw_graph`]などの、ほかの描画には影響しません。
/// 設定したものをすべて破棄しても、設定を変えるまで残ります。
///
/// 失敗した関数は、設定を変えません。描画を使わない設定では、[`GraphicsError::Disabled`]を返します。
impl Dx {
    /// 使う頂点シェーダーを設定します。`None`(既定値)なら外します。`SetUseVertexShader`に当たります。
    ///
    /// 外している間の3D描画と、2D描画([`Dx::draw_primitive_2d_to_shader`]など)では、ライブラリの頂点シェーダーを使います。
    /// モデルの描画([`Dx::set_use_model_orig_shader`])では、必ず設定してください。
    ///
    /// # Errors
    ///
    /// 終了した[`Dx`]か別の[`Dx`]で読み込んだシェーダーのとき、[`Error::HandleOwnerMismatch`]を返します。
    pub fn set_use_vertex_shader(&self, shader: Option<&VertexShader>) -> Result<(), Error> {
        let inner = self.enter();
        shader.map(|shader| shader.0.get(inner)).transpose()?;
        let graphics = inner.graphics.get()?;
        replace(
            &graphics.user_shader,
            |setting| &mut setting.vertex,
            shader.cloned(),
        );
        Ok(())
    }

    /// 使うジオメトリシェーダーを設定します。`None`(既定値)なら外します。`SetUseGeometryShader`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_use_vertex_shader`]と同じです。
    pub fn set_use_geometry_shader(&self, shader: Option<&GeometryShader>) -> Result<(), Error> {
        let inner = self.enter();
        shader.map(|shader| shader.0.get(inner)).transpose()?;
        let graphics = inner.graphics.get()?;
        replace(
            &graphics.user_shader,
            |setting| &mut setting.geometry,
            shader.cloned(),
        );
        Ok(())
    }

    /// 使うピクセルシェーダーを設定します。`None`(既定値)なら外します。`SetUsePixelShader`に当たります。
    ///
    /// # Errors
    ///
    /// [`Dx::set_use_vertex_shader`]と同じです。
    pub fn set_use_pixel_shader(&self, shader: Option<&PixelShader>) -> Result<(), Error> {
        let inner = self.enter();
        shader.map(|shader| shader.0.get(inner)).transpose()?;
        let graphics = inner.graphics.get()?;
        replace(
            &graphics.user_shader,
            |setting| &mut setting.pixel,
            shader.cloned(),
        );
        Ok(())
    }

    /// 頂点、ジオメトリ、ピクセルシェーダーが読む画像を設定します。`SetUseTextureToShader`に当たります。
    ///
    /// `stage`は、HLSLの`t0`から`t15`の番号です。同じ番号のサンプラー(`s0`から`s15`)は、[`Dx::set_draw_mode`]と
    /// [`Dx::set_texture_address_mode_uv`]の設定に従います。`None`(既定値)なら外します。画像のない番号を読むと、0になります。
    /// ただし、[`Dx::set_use_shadow_map`]で設定したシャドウマップは、設定していない8番から10番で読めます。
    /// モデルを描くときは、材質の画像も読めます([`Dx::set_use_model_orig_shader`])。
    ///
    /// 画像は、テクスチャの全体を渡します。[`Dx::derivation_graph`]などで作った、テクスチャの一部を使う画像でも同じです。
    /// キューブマップは、HLSLの`TextureCube`で読みます。
    ///
    /// 頂点シェーダーとジオメトリシェーダーで読むときは、`SampleLevel`か`Load`を使います。
    /// 機能レベル10.0未満のデバイスでは、ピクセルシェーダーだけが画像を読めます。
    ///
    /// 描画先にしている画像を設定すると、描くときに[`GraphicsError::DrawScreenInUse`]になります。
    ///
    /// # Errors
    ///
    /// - `stage`が16以上のとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]の画像のとき: [`Error::HandleOwnerMismatch`]
    pub fn set_use_texture_to_shader(
        &self,
        stage: usize,
        graph: Option<&Graph>,
    ) -> Result<(), Error> {
        let inner = self.enter();
        graph.map(|graph| graph.get(inner)).transpose()?;
        let graphics = inner.graphics.get()?;
        if stage >= STAGE_NUM {
            return Err(CoreError::invalid_argument("stage", "16より小さくしてください").into());
        }
        replace(
            &graphics.user_shader,
            |setting| &mut setting.textures[stage],
            graph.cloned(),
        );
        Ok(())
    }

    /// `shader_type`のシェーダーが、HLSLの`b0`から`b13`のうち`slot`番目として読む定数バッファを設定します。
    /// `SetShaderConstantBuffer`に当たります。
    ///
    /// `None`(既定値)なら外します。設定していない番号では、頂点シェーダーの0から3と、ピクセルシェーダーの0から2で、
    /// ライブラリの行列などを読めます。内容は、[`Dx::draw_primitive_3d_to_shader`]などの説明にあります。
    /// ほかの番号を読むと、0になります。
    /// 同じバッファを、複数の種類のシェーダーと番号に設定できます。
    ///
    /// # Errors
    ///
    /// - `slot`が14以上のとき: [`CoreError::InvalidArgument`]
    /// - 終了した[`Dx`]か別の[`Dx`]のバッファのとき: [`Error::HandleOwnerMismatch`]
    pub fn set_shader_constant_buffer(
        &self,
        buffer: Option<&ShaderConstantBuffer>,
        shader_type: ShaderType,
        slot: usize,
    ) -> Result<(), Error> {
        let inner = self.enter();
        buffer.map(|buffer| buffer.get(inner)).transpose()?;
        let graphics = inner.graphics.get()?;
        if slot >= CONSTANT_BUFFER_SLOT_NUM {
            return Err(CoreError::invalid_argument("slot", "14より小さくしてください").into());
        }
        replace(
            &graphics.user_shader,
            |setting| &mut setting.constant_buffers[shader_type.index()][slot],
            buffer.cloned(),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 機能レベルから使えるシェーダーモデルを決める() {
        use FeatureLevel::*;
        for (level, model) in [
            (Level9_1, ShaderModel::Model2_0),
            (Level9_2, ShaderModel::Model2_0),
            (Level9_3, ShaderModel::Model2_0),
            (Level10_0, ShaderModel::Model4_0),
            (Level10_1, ShaderModel::Model4_1),
            (Level11_0, ShaderModel::Model5_0),
            (Level11_1, ShaderModel::Model5_0),
        ] {
            assert_eq!(ShaderModel::newest(level), model);
        }
    }

    #[test]
    fn 種類の位置は一覧の順と一致する() {
        assert_eq!(ShaderType::ALL.map(ShaderType::index), [0, 1, 2]);
    }

    #[test]
    fn 機能レベルと種類を確かめる() {
        use FeatureLevel::*;
        use ShaderType::*;

        let code = |shader_type, required_level| ShaderCode {
            shader_type,
            required_level,
        };
        for (shader_type, required) in [
            (Vertex, Level9_1),
            (Pixel, Level10_0),
            (Geometry, Level10_1),
            (Vertex, Level11_0),
        ] {
            for level in [
                Level9_1, Level9_3, Level10_0, Level10_1, Level11_0, Level11_1,
            ] {
                let expected = if level >= required {
                    Ok(())
                } else {
                    Err(GraphicsError::UnsupportedFeatureLevel { required })
                };
                let result = check_code(level, code(shader_type, required), shader_type);
                assert_eq!(result, expected);
            }
        }
        // 機能レベル9のデバイスには、ジオメトリシェーダーがない。
        let required = Level10_0;
        assert_eq!(
            check_code(Level9_3, code(Geometry, Level9_1), Geometry),
            Err(GraphicsError::UnsupportedFeatureLevel { required })
        );
        // 使えない機能レベルでも、種類の違いを先に知らせる。
        assert_eq!(
            check_code(Level9_1, code(Pixel, Level11_0), Vertex),
            Err(GraphicsError::ShaderTypeMismatch {
                expected: Vertex,
                actual: Pixel
            })
        );
    }
}
