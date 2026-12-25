//! 画像の作成と、作った画像への画素の転送。

use std::rc::Rc;

use dxrust_core::{Error as CoreError, TextureFormat};

use super::{
    contents::keep_source,
    graph::{Graph, GraphTexture, image_error},
    graph_options::GraphOptions,
    graph_source::{GraphData, GraphSource},
    surfaces::Surfaces,
};
use crate::{Dx, Error, Rect};

/// 画像の作成と転送の関数です。
///
/// 描画を使わない設定では、[`GraphicsError::Disabled`](crate::GraphicsError::Disabled)を返します。
/// 終了した[`Dx`]や別の[`Dx`]で作った[`Graph`]を渡すと、[`Error::HandleOwnerMismatch`]を返します。
impl Dx {
    /// `source`から画像を作ります。`CreateGraphFromMem`や`CreateGraphFromSoftImage`などに当たります。
    ///
    /// `source`には、画像ファイルの名前や内容、イメージなどを渡します。[`GraphSource`]に一覧があります。
    /// 透過色などの扱いは[`Dx::load_graph`]と同じで、`options`で変えられます。
    /// デバイスが失われたときに内容を戻すため、メモリのデータやイメージから作った画像は、その複製を持ち続けます。
    /// 左右を反転するには[`GraphOptions::reverse`]を、ブレンド画像にするには[`GraphOptions::blend_graph`]を使います。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::{BaseImage, ColorData, GraphOptions, get_color};
    ///
    /// let mut image = BaseImage::new(32, 32, ColorData::ARGB8)?;
    /// image.fill(get_color(0, 128, 255));
    /// let square = dx.create_graph(&image, &GraphOptions::default())?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - `source`が画素を用意できないとき: その原因を表すエラー
    /// - ほかは、[`Dx::load_graph_with_options`]と同じです。
    ///
    /// [`GraphicsError::Disabled`](crate::GraphicsError::Disabled)は、`source`を読む前に返します。
    #[doc(alias = "CreateGraph")]
    #[doc(alias = "CreateGraphFromMem")]
    #[doc(alias = "CreateGraphFromBmp")]
    #[doc(alias = "CreateGraphFromGraphImage")]
    #[doc(alias = "CreateGraphFromGraphImage2")]
    #[doc(alias = "CreateGraphFromBaseImage")]
    #[doc(alias = "CreateGraphFromRectBaseImage")]
    #[doc(alias = "CreateGraphFromSoftImage")]
    #[doc(alias = "CreateGraphFromRectSoftImage")]
    pub fn create_graph(
        &self,
        source: &(impl GraphSource + ?Sized),
        options: &GraphOptions,
    ) -> Result<Graph, Error> {
        self.enter().graphics.get()?;
        let mut data = source.graph_data(self, options)?;
        let kept = keep_source(self, source, &data, options)?;
        let inner = self.enter();
        let graphics = inner.graphics.get()?;
        let file_path = data.file_path.take().map(Rc::from);
        let texture = GraphTexture::from_data(&graphics, data, options)?;
        texture.set_source(kept, options);
        Ok(Graph::from_texture(inner, texture, file_path))
    }

    /// 画像の内容を、`source`の画像に置き換えます。`ReloadGraph`や`ReCreateGraphFromMem`などに当たります。
    ///
    /// `source`は、`graph`と同じ大きさでなければなりません。`graph`の複製と、同じテクスチャを使う画像の
    /// 重なる部分も変わります。[`Dx::graph_file_path`]は、`source`のファイルに変わります。
    /// 先に描いた内容は変わりません。
    ///
    /// テクスチャの形式と、アルファの使い方は、`graph`を作ったときのままです。
    /// そのため、`options`のうち、`alpha_channel`、`color_bit_depth`、`cube_map`、`draw_valid`は使いません。
    /// ほかの設定は、[`Dx::create_graph`]と同じように、`source`の画素に適用します。
    /// `graph`がアルファを持たない形式なら、アルファは捨てます。
    ///
    /// ミップマップは、`source`に同じ数以上あり、`graph`がテクスチャの全体を使うならそれを使い、ほかの場合は作り直します。
    /// ただし、小さいミップマップを描画先にした画像では変わりません([`ScreenOptions::mip_levels`](crate::ScreenOptions::mip_levels))。
    /// `graph`がキューブマップなら、`source`にも6つの面が必要です。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
    /// use dxrust::GraphOptions;
    ///
    /// let player = dx.load_graph("player.png")?;
    /// dx.re_create_graph(&player, "player_damaged.png", &GraphOptions::default())?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// どの場合も、画像は変わりません。
    ///
    /// - `source`が画素を用意できないとき: その原因を表すエラー
    /// - `source`と`graph`の大きさが違うときと、アルファマスクの大きさが違うとき: [`CoreError::InvalidArgument`]
    /// - `graph`がキューブマップで、`source`に足りない面があるとき:
    ///   [`ImageError::SurfaceNotFound`](crate::ImageError::SurfaceNotFound)
    /// - `graph`が圧縮形式で、`source`が同じ形式の画像でないとき、`source`の変換やミップマップの作り直しが必要なとき、
    ///   `graph`がテクスチャの一部だけを使うとき: [`ImageError::UnsupportedFormat`](crate::ImageError::UnsupportedFormat)
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`](crate::ImageError::OutOfMemory)
    /// - 先に呼んだ描画に失敗したとき: [`Error::Graphics`]
    #[doc(alias = "ReloadGraph")]
    #[doc(alias = "ReloadGraphWithStrLen")]
    #[doc(alias = "ReCreateGraph")]
    #[doc(alias = "ReCreateGraphFromMem")]
    #[doc(alias = "ReCreateGraphFromBmp")]
    #[doc(alias = "ReCreateGraphFromGraphImage")]
    #[doc(alias = "ReCreateGraphFromGraphImage2")]
    #[doc(alias = "ReCreateGraphFromBaseImage")]
    #[doc(alias = "ReCreateGraphFromRectBaseImage")]
    #[doc(alias = "ReCreateGraphFromSoftImage")]
    #[doc(alias = "ReCreateGraphFromRectSoftImage")]
    pub fn re_create_graph(
        &self,
        graph: &Graph,
        source: &(impl GraphSource + ?Sized),
        options: &GraphOptions,
    ) -> Result<(), Error> {
        let mut data = self.transfer_source(graph, source, options)?;
        let resource = graph.get(self.enter())?;
        check_same_size(&data, resource.size())?;
        let file_path = data.file_path.take().map(Rc::from);
        self.transfer(graph, source, data, (0, 0), options)?;
        resource.file_path.replace(file_path);
        Ok(())
    }

    /// `source`の画像を、画像の`(x, y)`に転送します。`BltBmpOrGraphImageToGraph2`に当たります。
    ///
    /// `graph`からはみ出す部分は転送しません。`source`の一部だけを転送するには、
    /// [`BaseImage::derivation`](crate::BaseImage::derivation)で切り出したイメージを渡します。
    /// アルファも含めて置き換えます。混ぜて描くのではありません。
    ///
    /// `options`の使い方と、同じテクスチャを使う画像への影響は、[`Dx::re_create_graph`]と同じです。
    /// [`Dx::graph_file_path`]は変わりません。
    ///
    /// デバイスが失われたときに内容を戻すため、画像は、転送した画素を覚えます。画像の一部に転送すると、
    /// テクスチャの全体と同じ大きさのメモリを使います。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, atlas: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::{BaseImage, ColorData, GraphOptions, get_color};
    ///
    /// let mut mark = BaseImage::new(8, 8, ColorData::ARGB8)?;
    /// mark.fill(get_color(255, 0, 0));
    /// dx.blt_to_graph(&mark, 16, 24, atlas, &GraphOptions::default())?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// `source`と`graph`の大きさが違ってもよいことを除き、[`Dx::re_create_graph`]と同じです。
    /// 圧縮形式の画像には、同じ大きさの画像を(0, 0)に転送する場合だけ対応します。
    #[doc(alias = "BltBmpToGraph")]
    #[doc(alias = "BltBmpOrGraphImageToGraph")]
    #[doc(alias = "BltBmpOrGraphImageToGraph2")]
    pub fn blt_to_graph(
        &self,
        source: &(impl GraphSource + ?Sized),
        x: i32,
        y: i32,
        graph: &Graph,
        options: &GraphOptions,
    ) -> Result<(), Error> {
        let data = self.transfer_source(graph, source, options)?;
        self.transfer(graph, source, data, (x, y), options)
    }

    /// 同じ内容の、別のテクスチャを使う画像を作る。`PreparedGraph::with_mip_maps`で作った画像だけに使える。
    pub(crate) fn clone_graph(&self, graph: &Graph) -> Result<Graph, Error> {
        let inner = self.enter();
        let resource = graph.get(inner)?;
        let graphics = inner.graphics.get()?;
        let texture = resource.texture.duplicate(&graphics)?;
        Ok(Graph::from_texture(inner, texture, None))
    }

    /// 転送する画素を用意する。転送先が使えなければ、読む前に失敗させる。
    fn transfer_source(
        &self,
        graph: &Graph,
        source: &(impl GraphSource + ?Sized),
        options: &GraphOptions,
    ) -> Result<GraphData, Error> {
        let inner = self.enter();
        graph.get(inner)?;
        inner.graphics.get()?;
        let data = source.graph_data(self, options)?;
        data.check_alpha_mask()?;
        Ok(data)
    }

    fn transfer(
        &self,
        graph: &Graph,
        source: &(impl GraphSource + ?Sized),
        data: GraphData,
        position: (i32, i32),
        options: &GraphOptions,
    ) -> Result<(), Error> {
        let inner = self.enter();
        let resource = graph.get(inner)?;
        let texture = &resource.texture;
        let is_whole = position == (0, 0)
            && resource.uses_whole_texture()
            && (data.image.width(), data.image.height()) == (texture.width, texture.height);
        let kept = is_whole
            .then(|| keep_source(self, source, &data, options))
            .transpose()?;
        let surfaces = surfaces_for(texture.format, texture.cube_map, data, options)?;
        self.transfer_surfaces(graph, &surfaces, position, kept, options)
    }

    /// `surfaces`を、画像の`position`に書き込む。`kept`は、テクスチャの全体を置き換えるときの作成元。
    pub(super) fn transfer_surfaces(
        &self,
        graph: &Graph,
        surfaces: &Surfaces,
        position: (i32, i32),
        kept: Option<Rc<dyn GraphSource>>,
        options: &GraphOptions,
    ) -> Result<(), Error> {
        // 作成元を用意するときに、利用者のコードがデバイスを作り直していることがある。
        let inner = self.enter();
        let resource = graph.get(inner)?;
        let texture = &resource.texture;
        let area = resource.area.pixels;
        let columns = clip(position.0, surfaces.width, area.width());
        let rows = clip(position.1, surfaces.height, area.height());
        let (Some((src_x, x, width)), Some((src_y, y, height))) = (columns, rows) else {
            return Ok(());
        };
        let (left, top) = (area.left + x, area.top + y);
        let rect = Rect::new(left, top, left + width, top + height);
        let graphics = inner.graphics.get()?;
        // このテクスチャを使う、先に呼ばれた描画を済ませる。
        graphics.render_vertex()?;
        if kept.is_none() {
            // 失敗しうるため、画像を変える前に記録する。
            texture
                .record_part(surfaces, (src_x, src_y), rect)
                .map_err(image_error)?;
        }
        if texture.transfer(&graphics, surfaces, (src_x, src_y), rect)? {
            texture.finish(&graphics)?;
        }
        if let Some(kept) = kept {
            texture.set_source(kept, options);
        }
        Ok(())
    }
}

/// `data`の画素を、`format`のテクスチャに書き込む形に変換する。
pub(super) fn surfaces_for(
    format: TextureFormat,
    cube_map: bool,
    data: GraphData,
    options: &GraphOptions,
) -> Result<Surfaces, Error> {
    let options = GraphOptions {
        cube_map,
        draw_valid: None,
        ..options.clone()
    };
    Surfaces::for_texture(data.image, data.alpha_mask, &options, format).map_err(image_error)
}

/// 書き込む画像と作成元の大きさが等しいかを確かめる。
pub(super) fn check_same_size(data: &GraphData, size: (u32, u32)) -> Result<(), Error> {
    if (data.image.width(), data.image.height()) == size {
        Ok(())
    } else {
        let reason = "画像と同じ大きさの作成元が必要です";
        Err(CoreError::invalid_argument("source", reason).into())
    }
}

/// 長さ`src`の列を、長さ`dest`の列の`position`に置いたときに重なる部分の、転送元の位置、転送先の位置、長さ。
fn clip(position: i32, src: u32, dest: u32) -> Option<(u32, i32, i32)> {
    let position = i64::from(position);
    let start = position.max(0);
    let end = (position + i64::from(src)).min(dest.into());
    // `start`は0以上で、`end`は`dest`以下なので、画像の大きさに収まる。
    (start < end).then(|| {
        (
            (start - position) as u32,
            start as i32,
            (end - start) as i32,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::clip;

    #[test]
    fn 重なる部分を求める() {
        for (position, src, dest, expected) in [
            (0, 4, 4, Some((0, 0, 4))),
            (1, 2, 4, Some((0, 1, 2))),
            (3, 2, 4, Some((0, 3, 1))),
            (4, 2, 4, None),
            (-1, 4, 4, Some((1, 0, 3))),
            (-1, 6, 4, Some((1, 0, 4))),
            (-3, 4, 4, Some((3, 0, 1))),
            (-4, 4, 4, None),
            (i32::MAX, 4, 4, None),
            (i32::MIN, i32::MAX as u32, 4, None),
            // 2^31 - 1から左の画素だけが外れる。
            (-0x7FFF_FFFE, i32::MAX as u32, 4, Some((0x7FFF_FFFE, 0, 1))),
        ] {
            assert_eq!(
                clip(position, src, dest),
                expected,
                "{position}, {src}, {dest}"
            );
        }
    }
}
