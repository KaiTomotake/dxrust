//! 画像の画素の直接の読み書き。

use std::{
    fmt,
    ops::{Deref, DerefMut},
};

use dxrust_core::{BaseImage, Error as CoreError, ImageError, TextureFormat};

use super::graph::{Graph, image_error};
use crate::{Dx, Error};

/// [`Dx::graph_lock`]で取り出した、画像の画素です。
///
/// [`BaseImage`]として読み書きします。変えた内容は、[`GraphLock::unlock`]を呼ぶまで画像に反映されません。
/// 呼ばずに破棄すると、変えた内容を捨てます。
pub struct GraphLock<'a> {
    dx: &'a Dx,
    graph: Graph,
    image: BaseImage,
}

impl fmt::Debug for GraphLock<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GraphLock")
            .field("graph", &self.graph)
            .field("image", &self.image)
            .finish_non_exhaustive()
    }
}

impl Deref for GraphLock<'_> {
    type Target = BaseImage;

    fn deref(&self) -> &BaseImage {
        &self.image
    }
}

impl DerefMut for GraphLock<'_> {
    fn deref_mut(&mut self) -> &mut BaseImage {
        &mut self.image
    }
}

impl GraphLock<'_> {
    /// 画素を画像に書き込みます。`GraphUnLock`に当たります。
    ///
    /// ミップマップがあれば、作り直します。ただし、小さいミップマップを描画先にした画像では変わりません
    /// ([`ScreenOptions::mip_levels`](crate::ScreenOptions::mip_levels))。キューブマップでは、最初の面だけに書き込みます。
    /// 透過色は適用しません。先に描いた内容は変わりません。
    ///
    /// # Errors
    ///
    /// どの場合も、画像は変わりません。
    ///
    /// - イメージを、大きさか形式の違うものに置き換えていたとき: [`CoreError::InvalidArgument`]
    /// - 先に呼んだ描画に失敗したとき: [`Error::Graphics`]
    #[doc(alias = "GraphUnLock")]
    pub fn unlock(self) -> Result<(), Error> {
        let inner = self.dx.enter();
        let resource = self.graph.get(inner)?;
        let graphics = inner.graphics.get()?;
        let image = &self.image;
        if (image.width(), image.height()) != resource.size()
            || TextureFormat::from(image.color_data()) != resource.texture.format
        {
            let reason = "取り出したときと同じ大きさと形式のイメージが必要です";
            return Err(CoreError::invalid_argument("image", reason).into());
        }
        resource
            .texture
            .write(&graphics, 1, resource.area.pixels, image)
    }
}

/// 画像の画素を直接読み書きする関数です。
impl Dx {
    /// 画像の画素を取り出します。`GraphLock`に当たります。
    ///
    /// 返した値の画素を変え、[`GraphLock::unlock`]を呼ぶと、画像に反映します。
    /// 読むだけなら、[`GraphLock::unlock`]は必要ありません。
    /// 形式は、[`Dx::graph_texture_format`]が返すものです。キューブマップでは、最初の面を取り出します。
    ///
    /// `write_only`は、すべての画素を書き換えるかです。`true`なら、今の画素を読み込まず、0にした画素を返します。
    /// GPUの処理を待たないため、`false`より速くなります。
    ///
    /// ```no_run
    /// # fn example(dx: &dxrust::Dx, graph: &dxrust::Graph) -> Result<(), dxrust::Error> {
    /// use dxrust::get_color;
    ///
    /// let mut lock = dx.graph_lock(graph, false)?;
    /// lock.set_pixel(3, 5, get_color(255, 255, 0))?;
    /// lock.unlock()?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// - 圧縮形式の画像のとき: [`ImageError::UnsupportedFormat`]
    /// - メモリが足りないとき: [`ImageError::OutOfMemory`]
    /// - 描画を使わない設定のとき、先に呼んだ描画に失敗したとき、画素を読み込めないとき: [`Error::Graphics`]
    /// - 終了した[`Dx`]か別の[`Dx`]で作った画像のとき: [`Error::HandleOwnerMismatch`]
    #[doc(alias = "GraphLock")]
    pub fn graph_lock(&self, graph: &Graph, write_only: bool) -> Result<GraphLock<'_>, Error> {
        let inner = self.enter();
        let resource = graph.get(inner)?;
        let graphics = inner.graphics.get()?;
        let TextureFormat::Normal(color_data) = resource.texture.format else {
            return Err(image_error(ImageError::UnsupportedFormat));
        };
        let image = if write_only {
            let (width, height) = resource.size();
            BaseImage::new(width, height, color_data).map_err(image_error)?
        } else {
            resource.texture.read(&graphics, resource.area.pixels)?
        };
        Ok(GraphLock {
            dx: self,
            graph: graph.clone(),
            image,
        })
    }
}
