//! モデルのメッシュの描画。
//!
//! 描くメッシュの順序と、フレームの行列は、`crate::model`で求める。

mod buffers;
mod convert;
mod layout;
mod list;
mod material;

use std::{collections::HashMap, rc::Rc};

use dxrust_core::{
    ColorF,
    Error as CoreError,
    math::{MatrixD, VectorD},
};
use dxrust_model::{
    AlphaTest,
    CompareFunction,
    Material,
    MaterialType,
    Mesh,
    MeshDrawMaterial,
    ModelData,
    NormalTransform,
    SemiTransDrawMode,
    ShapeOffset,
    multiply_color,
};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer,
    ID3D11RenderTargetView,
    ID3D11ShaderResourceView,
};

pub(crate) use self::{
    buffers::ModelBuffers,
    convert::{
        blend_mode,
        cmp_type,
        culling,
        filter_draw_mode,
        to_address_mode,
        to_compare_function,
        to_draw_blend_mode,
        to_filter_mode,
        to_mesh_culling,
        to_texture_address_mode,
    },
    material::{MaterialExtra, ModelTextureSource},
};
use self::{
    buffers::{ListBuffers, ListGeometry, UserGeometry, create_map_vertices},
    layout::SkinInput,
    list::{ListData, Movement, Point, to_floats},
    material::{MapImage, MapSource, MapUse, has_specular, is_toon, parameter_value},
};
pub(super) use self::{layout::ModelVertexLayout, material::LINEAR_CLAMP};
use super::{
    Graphics,
    GraphicsState,
    MaterialParam,
    batch::{BoneRows, BufferDraw, Geometry, MaterialMaps, MeshEffect, Topology},
    blend::{BlendMode, ShaderBlend},
    depth_fog::{
        Culling,
        DepthKey,
        FogParam,
        IDENTITY_TEXTURE_TRANSFORM,
        RasterizerKey,
        TextureAddressMode,
        TextureTransform,
    },
    device::FeatureLevel,
    lighting::{Lighting, Surface},
    shader_constants::{ShaderConstants, ShaderInput},
    state::{BlendKey, CmpType, DrawMode, DrawSetting, DrawState, SamplerKey},
    transform::{Transform, rows_fit, view_rows},
    user_shader::{ShaderDefaults, ShaderDraw},
    vertex_buffer::VertexLayout,
};
use crate::{Error, GraphicsError, app::Inner};

/// 描かないメッシュの、材質のアルファの上限。原典と同じ値。
const MIN_ALPHA: f32 = 0.000_000_1;
/// 輪郭線を描かない太さの上限。原典と同じ値。
const MIN_OUTLINE_WIDTH: f32 = 0.000_001;
/// 画面での太さを指定しない輪郭線の、画面での太さの下限。原典と同じ値。
const DEFAULT_OUTLINE_DOT_WIDTH: f64 = 1.125;
/// 画面での太さを指定していないとみなす値の上限。原典と同じ値。
const MIN_OUTLINE_DOT_WIDTH: f32 = 0.000_000_1;

/// ビュー座標の法線を、そのまま使う行。
const IDENTITY_NORMALS: [[f32; 4]; 3] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];
/// ビュー座標とワールド座標のY座標を頂点に入れたときの、`view_rows`に当たる行。
const IDENTITY_ROWS: BoneRows = {
    let [x, y, z] = IDENTITY_NORMALS;
    [x, y, z, [0.0, 0.0, 0.0, 1.0]]
};

/// 3Dモデルの描画で出力する値です。DxLibの`DX_MV1_DRAWMODE_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ModelDrawMode {
    /// 通常の色。
    #[default]
    #[doc(alias = "DX_MV1_DRAWMODE_NORMAL")]
    Normal,
    /// 1つ目の描画先に法線、2つ目の描画先に位置を出力します。
    ///
    /// どちらも、カメラから見た座標(ビュー座標)です。アルファは1になります。
    ///
    /// - 法線は、-1から1の成分を、0から1に変えて、赤、緑、青に入れます。
    /// - 位置は、X、Y、Z座標を、そのまま赤、緑、青に入れます。浮動小数点数の描画先を使ってください。
    ///   奥行きは青に入ります。
    ///
    /// 2つ目の描画先は、[`Dx::set_render_target_to_shader`](crate::Dx::set_render_target_to_shader)で設定します。
    /// 設定しなければ、法線だけを出力します。
    #[doc(alias = "DX_MV1_DRAWMODE_NORMAL_DEPTH")]
    NormalDepth,
}

/// モデルごとの、描き方の設定。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ModelDrawSetting {
    pub(crate) use_z_buffer: bool,
    pub(crate) write_z_buffer: bool,
    pub(crate) z_cmp_type: CmpType,
    pub(crate) z_bias: i32,
    /// `None`なら、テクスチャごとの方法を使う。
    pub(crate) filter_mode: Option<DrawMode>,
    pub(crate) max_anisotropy: u8,
    pub(crate) wire_frame: bool,
    /// アルファを掛けた色を描画先に書き込むか。
    pub(crate) use_mul_alpha: bool,
    /// 面を描くか。
    pub(crate) show_normal: bool,
    pub(crate) show_outline: bool,
    /// 利用者のシェーダーでも、輪郭線を描くか。
    pub(crate) show_outline_orig_shader: bool,
}

/// すべてのモデルに共通の、描き方の設定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct ModelGlobalSetting {
    pub(crate) use_orig_shader: bool,
    pub(crate) draw_mode: ModelDrawMode,
    pub(crate) semi_trans_draw_mode: SemiTransDrawMode,
}

/// 描くモデル。
pub(crate) struct ModelSource<'a> {
    pub(crate) data: &'a ModelData,
    /// 材質の現在の値。
    pub(crate) materials: &'a [Material],
    pub(crate) material_extras: &'a [MaterialExtra],
    pub(crate) textures: Vec<ModelTextureSource<'a>>,
    pub(crate) buffers: &'a ModelBuffers,
    /// メッシュの番号ごとの、シェイプによる頂点の変化。変形しないメッシュは含まない。
    pub(crate) shape_offsets: &'a HashMap<usize, Vec<ShapeOffset>>,
    /// 変形したメッシュの頂点から作ったバッファ。
    pub(crate) shape_buffers: &'a ModelBuffers,
    /// フレームの座標をワールド座標に変える行列。
    pub(crate) frames: &'a [MatrixD],
    /// フレームごとの、メッシュの画像の座標の変換。
    pub(crate) texture_transforms: &'a [TextureTransform],
}

impl<'a> ModelSource<'a> {
    /// `index`番目の三角形のリスト。
    fn list(&self, index: usize) -> ListData<'a> {
        ListData::new(self.data, index, self.shape_offsets)
    }
}

/// モデルを描くために集めたもの。
///
/// 使えない値があれば何も描かずに`Error`を返せるように、すべてのメッシュの準備をしてから描く。
pub(crate) struct ModelPainter<'a> {
    state: &'a GraphicsState,
    graphics: Rc<Graphics>,
    /// 描き始めたときの設定。
    setting: DrawSetting,
    global: ModelGlobalSetting,
    model: ModelDrawSetting,
    transform: Transform,
    source: ModelSource<'a>,
    /// フレームごとの、ボーンの影響を受ける頂点をワールド座標に変える行列。
    bones: HashMap<usize, Rc<[MatrixD]>>,
    commands: Vec<Command>,
}

/// 1つの三角形のリストを描く命令。
struct Command {
    /// 描く並びを持つもの。
    geometry: SharedGeometry,
    outline: bool,
    state: DrawState,
    /// 画像がなければ`None`。
    texture: Option<ID3D11ShaderResourceView>,
    shader: Shader,
}

enum Shader {
    Library {
        lighting: Option<Box<Lighting>>,
        constants: [[f32; 4]; 11],
        bones: Option<Vec<BoneRows>>,
        /// 材質の2枚目以降の画像と、使う頂点バッファ。
        maps: Option<(Rc<MaterialMaps>, ID3D11Buffer)>,
    },
    User {
        layout: ModelVertexLayout,
        constants: ShaderConstants,
        /// 番号が1から7の画像。
        maps: UserMaps,
        shadow_maps: [Option<ID3D11ShaderResourceView>; 3],
    },
}

/// 利用者のシェーダーに渡す、番号が1から7の画像と、その読み方。
type UserMaps = [Option<(ID3D11ShaderResourceView, SamplerKey)>; 7];

/// 描く並びの持ち方。
enum SharedGeometry {
    /// モデルが持つ並び。
    List(Rc<ListBuffers>),
    /// CPUで動かした頂点の並び。
    Moved(ListGeometry),
}

/// メッシュのすべての三角形のリストに共通の描き方。
struct MeshDraw {
    state: DrawState,
    texture: Option<ID3D11ShaderResourceView>,
    texture_transform: TextureTransform,
    /// 色の倍率を掛けた材質。
    material: MaterialParam,
    use_vertex_diffuse: bool,
    use_vertex_specular: bool,
    factor_alpha: f32,
    lighting: Option<Box<Lighting>>,
    /// ライブラリのシェーダーで使う、2枚目以降の画像。
    maps: Option<Rc<MaterialMaps>>,
    user_maps: UserMaps,
    /// 利用者のシェーダーに、接線と従法線を渡すか。
    bump: bool,
    type_params: [f32; 3],
    /// 利用者のシェーダーに渡す、アルファテストの設定。
    alpha_test: Option<AlphaTest>,
    /// 輪郭線でなければ`None`。
    outline: Option<Outline>,
}

/// 輪郭線の太さ。
#[derive(Debug, Clone, Copy)]
struct Outline {
    /// 頂点の座標での太さ。
    width: f32,
    /// ビュー座標での太さの下限。
    min_width: f32,
    /// 頂点の座標の各軸に沿った長さ1を、フレームの行列でビュー座標に変換した長さのうち、最も大きいもの。
    scale: f64,
}

impl Outline {
    /// 利用者のシェーダーに渡す太さ。1つの値しか渡せないので、どの向きにも同じ拡大率で計算する。
    ///
    /// `is_moved`なら、ビュー座標に変換した頂点での長さで返す。
    fn user_width(self, is_moved: bool) -> f32 {
        let (width, min_width) = (f64::from(self.width), f64::from(self.min_width));
        let width = if is_moved {
            (width * self.scale).max(min_width)
        } else {
            width.max(min_width / self.scale)
        } as f32;
        if width.is_finite() { width } else { self.width }
    }
}

fn far_error() -> CoreError {
    CoreError::invalid_argument(
        "model",
        "カメラから見た位置か、フォグに使う高さが、f32で表せる範囲を超えることがあります",
    )
}

impl<'a> ModelPainter<'a> {
    pub(crate) fn new(
        inner: &'a Inner,
        model: ModelDrawSetting,
        source: ModelSource<'a>,
    ) -> Result<Self, Error> {
        let state = &inner.graphics;
        let graphics = state.get()?;
        let global = state.model.get();
        let painter = Self {
            setting: state.draw_setting.get(),
            transform: state.transform.borrow().clone(),
            state,
            graphics,
            global,
            model,
            source,
            bones: HashMap::new(),
            commands: Vec::new(),
        };
        let required = FeatureLevel::Level10_0;
        if painter.draws_normal_depth() && painter.graphics.device.feature_level < required {
            return Err(GraphicsError::UnsupportedFeatureLevel { required }.into());
        }
        Ok(painter)
    }

    fn draws_normal_depth(&self) -> bool {
        self.global.draw_mode == ModelDrawMode::NormalDepth
            && !self.global.use_orig_shader
            && !self.graphics.draws_shadow_map()
    }

    pub(crate) fn semi_trans_draw_mode(&self) -> SemiTransDrawMode {
        self.global.semi_trans_draw_mode
    }

    /// `mesh`番目のメッシュを描く準備をする。`list`が`Some`なら、その番号の三角形のリストだけを描く。
    pub(crate) fn prepare(
        &mut self,
        mesh: usize,
        list: Option<usize>,
        draw_material: &MeshDrawMaterial,
    ) -> Result<(), Error> {
        let data = self.source.data;
        let mesh = &data.meshes()[mesh];
        let material = &self.source.materials[mesh.material];
        // 非数も描かない。
        let is_drawn = material.diffuse.a * draw_material.scale.diffuse_scale.a > MIN_ALPHA;
        if !draw_material.scale.visible || !is_drawn {
            return Ok(());
        }
        let lists = list.map_or(mesh.triangle_lists.clone(), |list| list..list + 1);
        if self.model.show_normal {
            let draw = self.surface_draw(mesh, material, draw_material)?;
            for list in lists.clone() {
                self.prepare_list(&draw, list)?;
            }
        }
        if self.draws_outline(material) {
            let draw = self.outline_draw(mesh, material, draw_material);
            for list in lists {
                self.prepare_list(&draw, list)?;
            }
        }
        Ok(())
    }

    fn draws_outline(&self, material: &Material) -> bool {
        let toon = &material.toon;
        let visible = if self.global.use_orig_shader {
            self.model.show_outline_orig_shader
        } else {
            // 法線と位置の出力では、輪郭線の色が混ざらないようにする。
            self.model.show_outline && !self.draws_normal_depth()
        };
        visible
            && !self.graphics.draws_shadow_map()
            && is_toon(material)
            && (toon.outline_width > MIN_OUTLINE_WIDTH
                || toon.outline_dot_width > MIN_OUTLINE_WIDTH)
    }

    /// メッシュの面の描き方。
    fn surface_draw(
        &self,
        mesh: &Mesh,
        material: &Material,
        draw_material: &MeshDrawMaterial,
    ) -> Result<MeshDraw, Error> {
        let scale = &draw_material.scale;
        let scaled = MaterialParam {
            diffuse: multiply_color(material.diffuse, scale.diffuse_scale),
            ambient: multiply_color(material.ambient, scale.ambient_scale),
            specular: multiply_color(material.specular, scale.specular_scale),
            emissive: multiply_color(material.emissive, scale.emissive_scale),
            power: material.power,
        };
        let maps = self.map_source();
        let texture_index = material
            .diffuse_layers
            .first()
            .and_then(|layer| layer.texture);
        let texture = maps
            .layer(&material.diffuse_layers, 0)?
            .map(|(image, _)| image);
        // 画像がなければ、テクスチャの設定も使わない。
        let [u, v] = match (texture_index, &texture) {
            (Some(index), Some(_)) => self.source.textures[index].info.scale,
            _ => [1.0; 2],
        };
        // テクスチャの倍率を掛けてから、フレームの変換をする。
        let texture_transform =
            self.source.texture_transforms[mesh.frame].map(|[a, b, c]| [a * u, b * v, c]);

        let lights = &self.state.lights;
        let shows_color = !self.graphics.draws_shadow_map() && !self.draws_normal_depth();
        let lighting_mode = (lights.material.get())
            .lighting_mode(
                self.graphics.device.feature_level,
                self.graphics.uses_shadow_map(),
            )
            .filter(|_| shows_color && !self.global.use_orig_shader);
        let extra = self.source.material_extras[mesh.material];
        // 材質の値を描く種類の、描く値。
        let value = parameter_value(material.toon.material_type, extra.type_params, &scaled)
            .filter(|_| shows_color && !self.global.use_orig_shader);
        // 値を描くときと、利用者のシェーダーと、機能レベル10.0未満では、2枚目以降の画像を使う計算をしない。
        let can_use_maps = value.is_none()
            && !self.global.use_orig_shader
            && self.graphics.device.feature_level >= FeatureLevel::Level10_0;
        let map_use = match lighting_mode {
            Some(_) => MapUse::Lit,
            None if self.draws_normal_depth() => MapUse::Normal,
            None => MapUse::Unlit,
        };
        let uses_specular = mesh.use_vertex_specular_color || has_specular(scaled.specular);
        let material_maps = if can_use_maps {
            maps.material_maps(material, map_use, texture.as_ref(), uses_specular)?
        } else {
            None
        };
        let lighting = lighting_mode.map(|_| {
            Box::new(Lighting {
                constants: lights.constants_with_material(&self.transform, [1.0; 3], &scaled),
                shadow: self.graphics.shadow(&self.transform.camera.inverse_view),
            })
        });
        let surface = Surface {
            lighting: lighting_mode,
            ..Default::default()
        };

        let mut state = self.mesh_state(material, draw_material, extra, surface);
        if let Some(texture) = &texture {
            state.sampler = texture.sampler;
        }
        // 画像がなければ、反転する色もない。
        state.shader.inverse &= texture.is_some();
        // アルファを持たない画像では、画像のアルファの値が決まらない。`material_maps`があれば、シェーダーが直す。
        state.ignore_graph_alpha =
            material_maps.is_none() && texture.as_ref().is_some_and(MapImage::is_opaque);
        state.rasterizer.culling = if self.graphics.draws_shadow_map() {
            // 薄い面の裏も、影を落とす。
            Culling::None
        } else {
            culling(mesh.back_culling)
        };
        if let Some(three_d) = &mut state.three_d {
            three_d.texture_transform = texture_transform;
            three_d.effect = self.draws_normal_depth().then_some(MeshEffect::NormalDepth);
        }
        let mut draw = MeshDraw {
            state,
            texture: texture.map(|texture| texture.view),
            texture_transform,
            material: scaled,
            use_vertex_diffuse: mesh.use_vertex_diffuse_color,
            use_vertex_specular: mesh.use_vertex_specular_color,
            factor_alpha: factor_alpha(material, draw_material),
            lighting,
            maps: material_maps.map(Rc::new),
            user_maps: self.user_maps(&maps, material)?,
            bump: !material.normal_layers.is_empty(),
            type_params: extra.type_params,
            alpha_test: material.alpha_test,
            outline: None,
        };
        if let Some(value) = value {
            draw.show_value(value);
        }
        Ok(draw)
    }

    fn map_source(&self) -> MapSource<'_> {
        MapSource {
            graphics: &self.graphics,
            textures: &self.source.textures,
            filter_mode: self.model.filter_mode,
            max_anisotropy: self.model.max_anisotropy,
        }
    }

    /// 利用者のシェーダーに渡す、番号が1から7の画像。
    fn user_maps(&self, maps: &MapSource<'_>, material: &Material) -> Result<UserMaps, Error> {
        if !self.global.use_orig_shader {
            return Ok(UserMaps::default());
        }
        let first = |layers| Ok::<_, Error>(maps.layer(layers, 0)?.map(|(image, _)| image));
        let toon = &material.toon;
        let is_toon = is_toon(material);
        let grads = if is_toon {
            let diffuse = maps.grad(toon.diffuse_grad_texture, |texture| {
                if toon.material_type == MaterialType::Toon {
                    maps.default_grad(texture)
                } else {
                    Ok(maps.white())
                }
            })?;
            let specular = maps.grad(toon.specular_grad_texture, |texture| {
                maps.default_grad(texture)
            })?;
            [Some(diffuse), Some(specular)]
        } else {
            [None, None]
        };
        let [diffuse_grad, specular_grad] = grads;
        let sphere = match toon.sphere_map_texture {
            Some(index) if is_toon => maps.image(index)?,
            _ => None,
        };
        let vivid = if is_toon {
            let textures = self.graphics.toon_textures()?;
            Some((textures.vivid(&self.graphics.device)?.clone(), LINEAR_CLAMP))
        } else {
            None
        };
        let slot = |image: Option<MapImage>| image.map(|image| (image.view, image.sampler));
        Ok([
            slot(first(&material.normal_layers)?),
            slot(Some(
                first(&material.specular_layers)?.unwrap_or_else(|| maps.white()),
            )),
            slot(diffuse_grad),
            slot(specular_grad),
            slot(sphere),
            vivid,
            slot((maps.layer(&material.diffuse_layers, 1)?).map(|(image, _)| image)),
        ])
    }

    /// メッシュの輪郭線の描き方。
    fn outline_draw(
        &self,
        mesh: &Mesh,
        material: &Material,
        draw_material: &MeshDrawMaterial,
    ) -> MeshDraw {
        let extra = self.source.material_extras[mesh.material];
        let mut state = self.mesh_state(material, draw_material, extra, Surface::default());
        state.shader.inverse = false;
        // 裏側の面だけを広げて描き、表の面からはみ出した部分を輪郭線にする。
        state.rasterizer.culling = Culling::Right;
        if let Some(three_d) = &mut state.three_d {
            three_d.texture_transform = IDENTITY_TEXTURE_TRANSFORM;
            three_d.effect = Some(MeshEffect::Outline);
        }
        let black = ColorF::new(0.0, 0.0, 0.0, 0.0);
        MeshDraw {
            state,
            texture: None,
            texture_transform: IDENTITY_TEXTURE_TRANSFORM,
            material: MaterialParam {
                diffuse: ColorF {
                    a: 1.0,
                    ..material.toon.outline_color
                },
                ambient: black,
                specular: black,
                emissive: black,
                power: 0.0,
            },
            use_vertex_diffuse: false,
            use_vertex_specular: false,
            factor_alpha: factor_alpha(material, draw_material),
            lighting: None,
            maps: None,
            user_maps: UserMaps::default(),
            bump: !material.normal_layers.is_empty(),
            type_params: extra.type_params,
            alpha_test: material.alpha_test,
            outline: Some(self.outline(mesh, material)),
        }
    }

    /// 輪郭線の太さを求める。
    ///
    /// 遠くでも細くなりすぎないように、画面での太さが、材質の設定か、`DEFAULT_OUTLINE_DOT_WIDTH`以上になるようにする。
    /// 画面での太さは、フレームの原点の位置で考える。
    fn outline(&self, mesh: &Mesh, material: &Material) -> Outline {
        let toon = &material.toon;
        let view = &self.transform.camera.view;
        let local_view = self.source.frames[mesh.frame] * *view;
        let [x, y, z, origin] = (local_view.m).map(|row| VectorD::new(row[0], row[1], row[2]));
        let screen_x = |position: VectorD| {
            let position = position
                .with_w(1.0)
                .transform(&self.transform.projection_viewport);
            position.x / position.w
        };
        let right = origin + VectorD::new(1.0, 0.0, 0.0);
        let dots = (screen_x(right) - screen_x(origin)).abs();
        let dot_width = if toon.outline_dot_width < MIN_OUTLINE_DOT_WIDTH {
            DEFAULT_OUTLINE_DOT_WIDTH
        } else {
            f64::from(toon.outline_dot_width)
        };
        let min_width = (dot_width / dots) as f32;
        Outline {
            width: if toon.outline_width.is_finite() {
                toon.outline_width.max(0.0)
            } else {
                0.0
            },
            // 有限でなければ、画面のどこにも映らず、太さを決められない。
            min_width: if min_width.is_finite() {
                min_width
            } else {
                0.0
            },
            scale: x.size().max(y.size()).max(z.size()),
        }
    }

    /// メッシュを描く状態のうち、材質、モデル、メッシュの設定で決まるもの。輝度、ブレンドモードなどの描画の設定は使わない。
    fn mesh_state(
        &self,
        material: &Material,
        draw_material: &MeshDrawMaterial,
        extra: MaterialExtra,
        surface: Surface,
    ) -> DrawState {
        let setting = &self.setting;
        let (blend_mode, mul_alpha) = if self.draws_normal_depth() {
            (BlendMode::NoBlend, false)
        } else {
            match blend_mode(draw_material.blend_mode(material)) {
                BlendMode::Alpha if self.model.use_mul_alpha => (BlendMode::PmaAlpha, true),
                BlendMode::Add if self.model.use_mul_alpha => (BlendMode::PmaAdd, true),
                mode => (mode, false),
            }
        };
        let preset = blend_mode.preset();
        let mut shader = preset.shader;
        if mul_alpha {
            // 画像にはアルファが掛かっていないので、最後に掛ける。
            shader = BlendMode::Alpha.preset().shader;
            shader.mul_alpha = true;
        }
        let alpha_test = material.alpha_test.map_or(([true; 3], 0), |test| {
            alpha_test(test.function, test.reference)
        });
        let mut state =
            setting
                .solid_state(Topology::Triangles)
                .into_3d(setting, &self.transform, surface);
        state.blend = BlendKey {
            blend: preset.blend,
            write_alpha: state.blend.write_alpha || self.draws_normal_depth(),
        };
        state.shader = shader;
        state.ignore_graph_color = false;
        state.ignore_graph_alpha = false;
        state.alpha_test = alpha_test;
        state.add_color = extra.add_color;
        state.sampler = SamplerKey {
            draw_mode: DrawMode::Nearest,
            max_anisotropy: 1,
            address: [TextureAddressMode::Clamp; 2],
            largest_mip_map: false,
        };
        state.depth = self.model.use_z_buffer.then_some(DepthKey {
            cmp_type: self.model.z_cmp_type,
            write: self.model.write_z_buffer,
        });
        state.rasterizer = RasterizerKey {
            culling: Culling::None,
            z_bias: if self.model.use_z_buffer {
                self.model.z_bias
            } else {
                0
            },
            wire_frame: self.model.wire_frame,
        };
        state
    }

    /// `list`番目の三角形のリストを描く準備をする。
    fn prepare_list(&mut self, draw: &MeshDraw, list: usize) -> Result<(), Error> {
        let device = &self.graphics.device;
        let index = list;
        let list = self.source.list(index);
        let buffers = if list.is_deformed() {
            self.source.shape_buffers
        } else {
            self.source.buffers
        };
        let Some(buffers) = buffers.get(device, index, list)? else {
            return Ok(());
        };
        let bones = self.bone_matrices(list.triangles.mesh);
        let use_height = self.setting.depth_fog.uses_height();
        let view = &self.transform.camera.view;
        let user = self.global.use_orig_shader;
        let gpu_skin = user || self.graphics.device.feature_level >= FeatureLevel::Level10_0;
        let is_moved = match list.movement() {
            Movement::Rigid => false,
            Movement::Skin { .. } => !gpu_skin,
            Movement::FreeSkin => true,
        };
        let outline_width = draw.outline.map(|outline| {
            if user {
                outline.user_width(is_moved)
            } else {
                outline.width
            }
        });
        let extent = buffers.extent + outline_width.unwrap_or_default();
        let to_rows = |matrix: &MatrixD| -> Result<BoneRows, CoreError> {
            let rows = view_rows(matrix, view, use_height);
            if !rows_fit(&rows, extent) {
                return Err(far_error());
            }
            Ok(rows.map(|row| row.map(|value| value as f32)))
        };

        let mut normals = [[0.0; 4]; 3];
        let mut palette = None;
        let mut rows = IDENTITY_ROWS;
        let mut points: Option<Vec<Point>> = None;
        match list.movement() {
            Movement::Rigid => {
                let matrix = &self.source.frames[list.mesh.frame];
                rows = to_rows(matrix)?;
                normals = NormalTransform::new(matrix, view).to_f32();
            }
            Movement::Skin { bones: used, .. } if !is_moved => {
                palette = Some(
                    used.iter()
                        .map(|&bone| to_rows(&bones[bone]))
                        .collect::<Result<Vec<_>, _>>()?,
                );
            }
            Movement::Skin { .. } | Movement::FreeSkin => {
                // 利用者のシェーダーでは、輪郭線の分は、シェーダーが広げる。
                let outline = draw.outline.filter(|_| !user);
                points = Some(moved_points(list, &bones, view, use_height, outline)?);
                normals = IDENTITY_NORMALS;
            }
        }

        let device = &self.graphics.device;
        let (geometry, shader) = if user {
            let (geometry, layout) = match points {
                Some(points) => {
                    let layout = ModelVertexLayout {
                        bump: draw.bump,
                        skin: SkinInput::None,
                    };
                    let moved = UserGeometry::new(device, list, layout, points.into_iter())?;
                    (SharedGeometry::Moved(moved.geometry), moved.layout)
                }
                None => {
                    let layout = buffers.user(device, list, draw.bump)?.layout;
                    (SharedGeometry::List(buffers), layout)
                }
            };
            self.graphics
                .check_user_shader(VertexLayout::Model(layout))?;
            (
                geometry,
                self.user_shader(
                    draw,
                    layout,
                    outline_width.unwrap_or_default(),
                    rows,
                    palette.as_deref(),
                ),
            )
        } else {
            // CPUで動かした頂点は、もう広げてある。
            let outline = draw.outline.filter(|_| !is_moved);
            let constants = draw.constants(&rows, normals, outline);
            let maps = match &draw.maps {
                Some(maps) => {
                    let vertices = match &points {
                        Some(points) => create_map_vertices(device, list, points.iter().copied())?,
                        None => buffers.maps(device, list)?.clone(),
                    };
                    Some((Rc::clone(maps), vertices))
                }
                None => None,
            };
            let geometry = match points {
                Some(points) => {
                    let moved = buffers.library.moved(device, list, points.into_iter())?;
                    SharedGeometry::Moved(moved)
                }
                None => SharedGeometry::List(buffers),
            };
            let shader = Shader::Library {
                lighting: draw.lighting.clone(),
                constants,
                bones: palette,
                maps,
            };
            (geometry, shader)
        };
        self.commands.push(Command {
            geometry,
            outline: draw.outline.is_some(),
            state: draw.state,
            texture: draw.texture.clone(),
            shader,
        });
        Ok(())
    }

    fn user_shader(
        &self,
        draw: &MeshDraw,
        layout: ModelVertexLayout,
        outline_width: f32,
        local_view: BoneRows,
        bones: Option<&[BoneRows]>,
    ) -> Shader {
        let shadow = self.graphics.shadow(&self.transform.camera.inverse_view);
        let constants = ShaderConstants::new(&ShaderInput {
            setting: &self.setting,
            lights: &self.state.lights,
            transform: &self.transform,
            projection: &self.transform.projection_viewport,
            shadow: shadow.as_ref(),
            target_size: self.graphics.target.borrow().screen.size(),
            reversed_z: self.graphics.device.reversed_z,
            material: draw.material,
            use_vertex_diffuse: draw.use_vertex_diffuse,
            use_vertex_specular: draw.use_vertex_specular,
            uses_specular: draw.use_vertex_specular || has_specular(draw.material.specular),
            factor_alpha: draw.factor_alpha,
            mul_alpha: draw.state.shader.mul_alpha,
            alpha_test: draw.alpha_test,
            type_params: draw.type_params,
            add_color: draw.state.add_color,
            outline_width,
            texture_transform: draw.texture_transform,
            local_view,
            bones,
        });
        Shader::User {
            layout,
            constants,
            maps: draw.user_maps.clone(),
            shadow_maps: shadow.map(|shadow| shadow.maps).unwrap_or_default(),
        }
    }

    /// `mesh`番目のメッシュのフレームが使うボーンの行列。
    fn bone_matrices(&mut self, mesh: usize) -> Rc<[MatrixD]> {
        let ModelSource { data, frames, .. } = &self.source;
        let frame = data.meshes()[mesh].frame;
        let bones = self.bones.entry(frame).or_insert_with(|| {
            (data.frames()[frame].use_skin_bones.iter())
                .map(|&bone| data.skin_bones()[bone].matrix(frames))
                .collect()
        });
        Rc::clone(bones)
    }

    /// 確認用の線の両端の、ワールド座標を順に返す。線は、頂点の法線、三角形の辺の順に並ぶ。
    ///
    /// `normal_line_length`は、法線を表す線の長さ。`None`なら、法線の線を加えない。
    pub(crate) fn debug_lines(
        &mut self,
        normal_line_length: Option<f64>,
        has_polygon_line: bool,
    ) -> Vec<VectorD> {
        let data = self.source.data;
        let mut normal_lines = Vec::new();
        let mut polygon_lines = Vec::new();
        for list in 0..data.triangle_lists().len() {
            let list = self.source.list(list);
            let bones = self.bone_matrices(list.triangles.mesh);
            let points: Vec<_> = list
                .vertices()
                .map(|vertex| {
                    let matrix = match list.movement() {
                        Movement::Rigid => self.source.frames[list.mesh.frame],
                        Movement::Skin { .. } | Movement::FreeSkin => vertex.blend_bones(&bones),
                    };
                    let position = vertex.position().transform(&matrix);
                    let [normal, ..] = vertex.directions();
                    let normal = NormalTransform::new(&matrix, &MatrixD::IDENTITY).apply(normal);
                    (position, normal)
                })
                .collect();
            for &[a, b, c] in list.triangles.indices.as_chunks::<3>().0 {
                let triangle = [a, b, c].map(|index| points[usize::from(index)]);
                if let Some(length) = normal_line_length {
                    let line = |(position, normal)| [position, position + normal * length];
                    normal_lines.extend(triangle.into_iter().flat_map(line));
                }
                if has_polygon_line {
                    let [a, b, c] = triangle.map(|(position, _)| position);
                    polygon_lines.extend([a, b, b, c, c, a]);
                }
            }
        }
        normal_lines.append(&mut polygon_lines);
        normal_lines
    }

    /// 準備した順に描く。マスクは、すべてを描いた結果に1回だけ使う。
    ///
    /// 描くものごとに使うと、画像のマスクの途中の値で混ぜるときに、手前の面に隠れる面も透けて見える。
    pub(crate) fn draw(self) -> Result<(), Error> {
        // 描く範囲は、どの描画でも同じである。
        let Some(first) = self.commands.first() else {
            return Ok(());
        };
        let graphics = &self.graphics;
        graphics.render_vertex()?;
        graphics.check_mask_graph()?;
        let size = graphics.target.borrow().screen.size();
        graphics.with_mask(&|| first.state.area_in(size), &|view| self.draw_to(view))
    }

    /// `with_mask`に渡されたビューに描く。
    fn draw_to(&self, view: &ID3D11RenderTargetView) -> Result<(), Error> {
        let graphics = &self.graphics;
        let second_target: Option<ID3D11RenderTargetView> = if self.draws_normal_depth() {
            let views = graphics.shader_target_views(&graphics.screen()?)?;
            views.into_iter().nth(1).flatten()
        } else {
            None
        };
        for command in &self.commands {
            let Some(geometry) = command.geometry() else {
                continue;
            };
            match &command.shader {
                Shader::Library {
                    lighting,
                    constants,
                    bones,
                    maps,
                } => {
                    if let Some(lighting) = lighting {
                        graphics.set_lighting(lighting)?;
                    }
                    let white = graphics.batch.white();
                    graphics.draw_buffer(
                        &command.state,
                        command.texture.as_ref().unwrap_or(white),
                        &BufferDraw {
                            geometry,
                            constants,
                            bones: bones.as_deref(),
                            maps: maps.as_ref().map(|(maps, vertices)| (&**maps, vertices)),
                            second_target: second_target.as_ref(),
                        },
                        Some(view),
                    )?;
                }
                Shader::User {
                    layout,
                    constants,
                    maps,
                    shadow_maps,
                } => {
                    let mut defaults = ShaderDefaults {
                        constant_buffers: (graphics.shader_constants)
                            .update(&graphics.device, constants)?,
                        ..Default::default()
                    };
                    let sampler = command.state.sampler;
                    let white = graphics.batch.white();
                    let texture = command.texture.as_ref().unwrap_or(white);
                    defaults.textures[0] = Some((texture.clone(), sampler));
                    defaults.textures[1..8].clone_from_slice(maps);
                    defaults.set_shadow_maps(shadow_maps);
                    graphics.draw_with_user_shader(
                        &self.setting,
                        &command.state,
                        &ShaderDraw {
                            geometry,
                            layout: Some(VertexLayout::Model(*layout)),
                            texture: None,
                        },
                        &defaults,
                        Some(view),
                    )?;
                }
            }
        }
        Ok(())
    }
}

impl Command {
    /// 描く並び。輪郭線を描く三角形がなければ`None`。
    fn geometry(&self) -> Option<&Geometry> {
        let geometry = match (&self.geometry, &self.shader) {
            (SharedGeometry::Moved(geometry), _) => geometry,
            (SharedGeometry::List(buffers), Shader::Library { .. }) => &buffers.library,
            (SharedGeometry::List(buffers), Shader::User { layout, .. }) => {
                buffers.made_user(*layout)?
            }
        };
        if self.outline {
            geometry.outline.as_ref()
        } else {
            Some(&geometry.surface)
        }
    }
}

impl MeshDraw {
    /// 色の代わりに、`value`の灰色を描く。原典と同じく、ライト、フォグ、不透明度は使わず、アルファは画像のものにする。
    fn show_value(&mut self, value: f32) {
        self.material.diffuse = ColorF::new(value, value, value, 1.0);
        self.use_vertex_diffuse = false;
        self.factor_alpha = 1.0;
        self.lighting = None;
        self.state.ignore_graph_color = true;
        self.state.add_color = [0; 3];
        self.state.shader = ShaderBlend {
            mul_alpha: self.state.shader.mul_alpha,
            ..BlendMode::Alpha.preset().shader
        };
        if let Some(three_d) = &mut self.state.three_d {
            three_d.surface = Surface::default();
            three_d.fogs = [FogParam::NONE; 2];
        }
    }

    /// ライブラリのシェーダーに渡す値。
    fn constants(
        &self,
        rows: &BoneRows,
        normals: [[f32; 4]; 3],
        outline: Option<Outline>,
    ) -> [[f32; 4]; 11] {
        let ColorF { r, g, b, a } = self.material.diffuse;
        let (diffuse_scale, diffuse_offset) = if self.use_vertex_diffuse {
            ([1.0, 1.0, 1.0, self.factor_alpha], [0.0; 4])
        } else {
            ([0.0; 4], [r, g, b, a * self.factor_alpha])
        };
        let ColorF { r, g, b, .. } = self.material.specular;
        let (specular_scale, specular_offset) = if self.use_vertex_specular {
            ([1.0, 1.0, 1.0, 0.0], [0.0; 4])
        } else {
            ([0.0; 4], [r, g, b, 0.0])
        };
        let [row_x, row_y, row_z, origin] = *rows;
        let [mut normal_x, mut normal_y, normal_z] = normals;
        if let Some(outline) = outline {
            normal_x[3] = outline.width;
            normal_y[3] = outline.min_width;
        }
        [
            row_x,
            row_y,
            row_z,
            origin,
            normal_x,
            normal_y,
            normal_z,
            diffuse_scale,
            diffuse_offset,
            specular_scale,
            specular_offset,
        ]
    }
}

/// CPUで動かした、すべての頂点のビュー座標での値を返す。輪郭線では、`outline`の太さだけ広げる。
fn moved_points(
    list: ListData<'_>,
    bones: &[MatrixD],
    view: &MatrixD,
    use_height: bool,
    outline: Option<Outline>,
) -> Result<Vec<Point>, CoreError> {
    list.vertices()
        .map(|vertex| {
            let matrix = vertex.blend_bones(bones);
            let [normal, tangent, binormal] = vertex.directions();
            let mut world = vertex.position().transform(&matrix);
            if let Some(Outline {
                width, min_width, ..
            }) = outline
            {
                let direction = normal.transform_sr(&matrix);
                let size = direction.transform_sr(view).size();
                if size > 0.0 {
                    let width = f64::from(width).max(f64::from(min_width) / size);
                    world += direction * width;
                }
            }
            let position = to_floats(world.transform(view));
            let height = if use_height { world.y as f32 } else { 0.0 };
            if !(position.iter().all(|value| value.is_finite()) && height.is_finite()) {
                return Err(far_error());
            }
            // 接線と従法線は、面に沿って動く。
            let along = |vector: VectorD| {
                let moved = vector.transform_sr(&matrix).transform_sr(view).normalize();
                to_floats(moved.unwrap_or(VectorD::new(0.0, 0.0, 0.0)))
            };
            Ok(Point {
                position,
                height,
                normal: to_floats(NormalTransform::new(&matrix, view).apply(normal)),
                tangent: along(tangent),
                binormal: along(binormal),
            })
        })
        .collect()
}

/// 不透明度に掛ける値。
fn factor_alpha(material: &Material, draw_material: &MeshDrawMaterial) -> f32 {
    draw_material.scale.opacity_rate * (draw_material.blend_param(material) as f32 / 255.0)
}

/// アルファが、`reference`より小さい、等しい、大きいときに描くかと、`reference`を返す。
///
/// 0から255の範囲の外の`reference`では、どのアルファも、小さいか大きいかのどちらかになる。
fn alpha_test(function: CompareFunction, reference: i32) -> ([bool; 3], u8) {
    let passes = cmp_type(function).passes();
    match u8::try_from(reference) {
        Ok(reference) => (passes, reference),
        Err(_) if reference < 0 => ([passes[2]; 3], 0),
        Err(_) => ([passes[0]; 3], 0),
    }
}
