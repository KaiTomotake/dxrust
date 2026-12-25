//! モデルの描画。

use dxrust_core::{ColorU8, Error as CoreError};
use dxrust_model::{Material, MeshDrawMaterial, ModelData};

use super::{Model, texture::TextureState};
use crate::{
    Dx,
    Error,
    graphics::{ModelPainter, ModelSource, ModelTextureSource, check_finite},
};

/// 描く範囲を決めるために使うもの。
struct Drawing<'a> {
    data: &'a ModelData,
    /// 材質の現在の値。
    materials: &'a [Material],
    textures: &'a [TextureState],
    /// メッシュごとの、色の倍率など。
    draw_materials: Vec<MeshDrawMaterial>,
}

impl Drawing<'_> {
    /// `frame`のメッシュ(`None`ならすべてのメッシュ)を、描く順に準備する。
    fn prepare_meshes(
        &self,
        painter: &mut ModelPainter<'_>,
        frame: Option<usize>,
    ) -> Result<(), Error> {
        let mode = painter.semi_trans_draw_mode();
        let is_semi_trans = |texture: usize| self.textures[texture].is_semi_trans();
        let order = self.data.draw_order(
            frame,
            self.materials,
            &self.draw_materials,
            mode,
            is_semi_trans,
        );
        for mesh in order {
            painter.prepare(mesh, None, &self.draw_materials[mesh])?;
        }
        Ok(())
    }
}

/// `index`が`len`より小さいかを確かめる。
pub(super) fn check_index(name: &'static str, index: usize, len: usize) -> Result<(), CoreError> {
    if index < len {
        Ok(())
    } else {
        Err(missing_index(name))
    }
}

/// モデルにない番号のエラー。
pub(super) const fn missing_index(name: &'static str) -> CoreError {
    CoreError::invalid_argument(name, "モデルにある番号にしてください")
}

/// 3Dモデルを描く関数です。
///
/// カメラとライトは、ほかの3D描画と同じものを使います。材質の色や画像、合成の方法は、モデルのデータに従い、
/// [`Dx::set_draw_bright`]、[`Dx::set_draw_blend_mode`]、[`Dx::set_material_param`]などの設定は使いません。
/// フォグ、描く範囲、マスク、シャドウマップ、[`Dx::set_write_alpha_channel_flag`]の設定は使います。
/// マスクは、1回の呼び出しで描くものの全体に、1回だけ働きます。
///
/// 材質の画像は、2枚目までのディフューズマップ、法線マップ、スペキュラマップと、トゥーンレンダリングの画像を使います。
/// 1枚目のディフューズマップのほかの画像を使う材質と、トゥーンレンダリングの材質では、[`Dx::set_use_pixel_lighting`]の設定に
/// よらず、画素ごとにライトを計算します。
///
/// デバイスの機能レベルが10.0より低いときは、1枚目のディフューズマップだけを使い、トゥーンレンダリングの材質も、普通の材質として
/// 描きます。
///
/// [`Dx::shadow_map_draw`]に渡した関数の中で描くと、シャドウマップに影を描きます。
///
/// 使えない値があれば、何も描かずに`Error`を返します。
///
/// # Errors
///
/// - 終了した[`Dx`]か別の[`Dx`]で作ったモデルのとき: [`Error::HandleOwnerMismatch`]
/// - 描画を使わない設定のとき: [`GraphicsError::Disabled`](crate::GraphicsError::Disabled)
/// - カメラから見た位置が、`f32`で表せる範囲を超えることがあるとき: [`CoreError::InvalidArgument`]
/// - モデルの画像か、マスクにした画像が、現在の描画先のとき: [`GraphicsError::DrawScreenInUse`](crate::GraphicsError::DrawScreenInUse)
/// - [`ModelDrawMode::NormalDepth`](crate::ModelDrawMode::NormalDepth)に設定していて、デバイスの機能レベルが10.0より低いとき:
///   [`GraphicsError::UnsupportedFeatureLevel`](crate::GraphicsError::UnsupportedFeatureLevel)
/// - [`ModelDrawMode::NormalDepth`](crate::ModelDrawMode::NormalDepth)に設定していて、2つ目の描画先の大きさか
///   マルチサンプルの設定が、描画先と違うとき:
///   [`GraphicsError::RenderTargetMismatch`](crate::GraphicsError::RenderTargetMismatch)
/// - モデルの画像に、[`Dx::set_model_texture_graph`]などで、キューブマップを渡していたとき: [`CoreError::InvalidArgument`]
/// - 利用者のシェーダーで描く設定のとき: [`Dx::draw_primitive_3d_to_shader_use_vertex_buffer`]と同じエラー
impl Dx {
    /// モデルを描きます。`MV1DrawModel`に当たります。
    ///
    /// 半透明のメッシュは、不透明なメッシュの後に描きます。位置による並べ替えはしません。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::Vector;
    ///
    /// let player = dx.load_model("player.mv1")?;
    /// dx.set_model_position(&player, Vector::new(320.0, 0.0, 300.0))?;
    /// while dx.process_message()? {
    ///     dx.clear_draw_screen()?;
    ///     dx.draw_model(&player)?;
    ///     dx.screen_flip()?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    #[doc(alias = "MV1DrawModel")]
    pub fn draw_model(&self, model: &Model) -> Result<(), Error> {
        self.draw_model_meshes(model, |drawing, painter| {
            drawing.prepare_meshes(painter, None)
        })
    }

    /// `frame_index`番目のフレームのメッシュを描きます。`MV1DrawFrame`に当たります。
    ///
    /// 子のフレームのメッシュは描きません。フレームにメッシュがなければ、何も描きません。
    ///
    /// # Errors
    ///
    /// `frame_index`番目のフレームがないときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1DrawFrame")]
    pub fn draw_model_frame(&self, model: &Model, frame_index: usize) -> Result<(), Error> {
        self.draw_model_meshes(model, |drawing, painter| {
            check_index("frame_index", frame_index, drawing.data.frames().len())?;
            drawing.prepare_meshes(painter, Some(frame_index))
        })
    }

    /// `mesh_index`番目のメッシュを描きます。`MV1DrawMesh`に当たります。
    ///
    /// [`Dx::set_model_semi_trans_draw_mode`]の設定は使いません。
    ///
    /// # Errors
    ///
    /// `mesh_index`番目のメッシュがないときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1DrawMesh")]
    pub fn draw_model_mesh(&self, model: &Model, mesh_index: usize) -> Result<(), Error> {
        self.draw_model_meshes(model, |drawing, painter| {
            check_index("mesh_index", mesh_index, drawing.data.meshes().len())?;
            painter.prepare(mesh_index, None, &drawing.draw_materials[mesh_index])
        })
    }

    /// モデルの`triangle_list_index`番目の三角形のリストを描きます。`MV1DrawTriangleList`に当たります。
    ///
    /// 三角形のリストは、メッシュを、一度に描ける大きさに分けたものです。
    /// [`Dx::set_model_semi_trans_draw_mode`]の設定は使いません。
    ///
    /// # Errors
    ///
    /// `triangle_list_index`番目の三角形のリストがないときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1DrawTriangleList")]
    pub fn draw_model_triangle_list(
        &self,
        model: &Model,
        triangle_list_index: usize,
    ) -> Result<(), Error> {
        self.draw_model_meshes(model, |drawing, painter| {
            let lists = drawing.data.triangle_lists();
            check_index("triangle_list_index", triangle_list_index, lists.len())?;
            let mesh = lists[triangle_list_index].mesh;
            let draw_material = &drawing.draw_materials[mesh];
            painter.prepare(mesh, Some(triangle_list_index), draw_material)
        })
    }

    /// 確認のために、モデルの法線と、三角形の辺と、当たり判定の直方体を、線で描きます。
    /// `MV1DrawModelDebug`に当たります。
    ///
    /// `normal_line_length`を渡すと、すべての頂点から、法線の向きに、その長さの線を描きます。長さは、モデルの拡大率に影響されません。
    /// `is_polygon_line`が`true`なら、三角形の辺を描きます。
    ///
    /// `is_collision_box`が`true`なら、[`Dx::setup_model_coll_info`]などで作った、すべての範囲の当たり判定の情報について、
    /// 三角形をまとめた直方体の辺を描きます。情報を作ったときか、最後に更新したときの位置に描きます。
    ///
    /// 表示しない設定のメッシュも描きます。描き方は、[`Dx::draw_line_3d`]と同じです。`color`のアルファは使いません。
    ///
    /// # Errors
    ///
    /// `normal_line_length`が無限大か非数のときも、[`CoreError::InvalidArgument`]を返します。
    #[doc(alias = "MV1DrawModelDebug")]
    pub fn draw_model_debug(
        &self,
        model: &Model,
        color: ColorU8,
        normal_line_length: Option<f32>,
        is_polygon_line: bool,
        is_collision_box: bool,
    ) -> Result<(), Error> {
        if let Some(length) = normal_line_length {
            check_finite("normal_line_length", [length])?;
        }
        let mut positions = self.with_model_painter(model, |_, mut painter| {
            Ok(painter.debug_lines(normal_line_length.map(f64::from), is_polygon_line))
        })?;
        if is_collision_box {
            let references = model.0.get(self.enter())?.references.borrow();
            positions.extend(references.collision_box_lines());
        }
        self.draw_world_lines_3d("model", &positions, ColorU8 { a: 255, ..color })
    }

    /// `prepare`で準備したものを描く。
    fn draw_model_meshes(
        &self,
        model: &Model,
        prepare: impl FnOnce(&Drawing<'_>, &mut ModelPainter<'_>) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.with_model_painter(model, |drawing, mut painter| {
            prepare(drawing, &mut painter)?;
            painter.draw()
        })
    }

    fn with_model_painter<R>(
        &self,
        model: &Model,
        draw: impl FnOnce(&Drawing<'_>, ModelPainter<'_>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let inner = self.enter();
        let resource = model.0.get(inner)?;
        let base = &resource.base;
        let state = resource.state.get();
        let data = &*base.data.borrow();
        let frames = resource.frame_matrices(data);
        let deformed = resource.deformed_meshes(data);
        let texture_transforms: Vec<_> = (resource.frames.borrow().iter())
            .map(|frame| frame.texture_transform)
            .collect();
        let materials = &*resource.materials.borrow();
        let textures = &*resource.textures.borrow();
        let painter = ModelPainter::new(
            inner,
            state.draw,
            ModelSource {
                data,
                materials: &materials.materials,
                material_extras: &materials.extras,
                textures: textures
                    .iter()
                    .map(|texture| ModelTextureSource {
                        info: &texture.info,
                        graph: texture.graph(),
                        is_missing: texture.is_missing(),
                    })
                    .collect(),
                buffers: &base.buffers,
                shape_offsets: &deformed.offsets,
                shape_buffers: &deformed.buffers,
                frames: &frames,
                texture_transforms: &texture_transforms,
            },
        )?;
        let drawing = Drawing {
            data,
            materials: &materials.materials,
            textures,
            draw_materials: resource.mesh_draw_materials(data),
        };
        draw(&drawing, painter)
    }
}
