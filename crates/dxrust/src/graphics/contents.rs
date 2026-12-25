//! 画像の内容の作成元。デバイスを作り直したときと、`reload_file_graph_all`で、内容を戻すために使う。

use std::{cell::RefCell, collections::HashSet, rc::Rc};

use dxrust_core::{Error as CoreError, ImageError, TextureFormat};

use super::{
    graph::{GraphTexture, image_error},
    graph_options::GraphOptions,
    graph_source::{GraphData, GraphSource, copy_base_image, copy_graph_image},
    surfaces::{CUBE_MAP_SURFACE_NUM, Surfaces, zeros},
};
use crate::{Dx, Error, Rect};

/// テクスチャの内容の作成元。
#[derive(Clone, Default)]
pub(super) struct Contents {
    /// 全体の作成元。なければ、すべての成分が0の画像から始める。
    whole: Option<Whole>,
    /// `whole`の後に、一部に書き込んだ画素。
    part: Option<Rc<PartPixels>>,
    /// 利用者がコールバックで内容を戻す設定でも、ライブラリが戻すか。モデルの画像に使う。
    is_library: bool,
}

/// テクスチャの全体の作成元。
#[derive(Clone)]
struct Whole {
    source: Rc<dyn GraphSource>,
    options: GraphOptions,
}

/// テクスチャの一部に書き込んだ画素。大きさは、書き込んだ回数によらず、テクスチャと同じである。
struct PartPixels {
    /// 面ごとの、テクスチャと同じ形式の画素。行の間に余白はない。
    surfaces: Vec<Vec<u8>>,
    /// 画素ごとの、書き込んだかどうか。
    written: Vec<bool>,
    /// まだ書き込んでいない画素の数。
    left: usize,
}

impl PartPixels {
    fn new(surface_num: u32, pixel_num: usize, pixel_byte: usize) -> Result<Self, ImageError> {
        let surfaces = (0..surface_num)
            .map(|_| zeros(pixel_num * pixel_byte))
            .collect::<Result<_, _>>()?;
        let mut written = Vec::new();
        written
            .try_reserve_exact(pixel_num)
            .map_err(|_| ImageError::OutOfMemory { bytes: pixel_num })?;
        written.resize(pixel_num, false);
        Ok(Self {
            surfaces,
            written,
            left: pixel_num,
        })
    }

    /// 書き込める値を返す。共有していれば、先に複製する。
    fn make_mut(this: &mut Rc<Self>, pixel_byte: usize) -> Result<Option<&mut Self>, ImageError> {
        if Rc::get_mut(this).is_none() {
            let mut copy = Self::new(this.surfaces.len() as u32, this.written.len(), pixel_byte)?;
            for (dest, source) in copy.surfaces.iter_mut().zip(&this.surfaces) {
                dest.copy_from_slice(source);
            }
            copy.written.copy_from_slice(&this.written);
            copy.left = this.left;
            *this = Rc::new(copy);
        }
        Ok(Rc::get_mut(this))
    }
}

/// `source`から作った`data`を、後からもう一度作れるものを返す。
pub(super) fn keep_source(
    dx: &Dx,
    source: &(impl GraphSource + ?Sized),
    data: &GraphData,
    options: &GraphOptions,
) -> Result<Rc<dyn GraphSource>, Error> {
    match source.restore_source(dx, options)? {
        Some(source) => Ok(source),
        None => Ok(Rc::new(KeptData::copy(data)?)),
    }
}

/// 複製しておいた画素。
pub(super) struct KeptData(GraphData);

impl KeptData {
    pub(super) fn copy(data: &GraphData) -> Result<Self, Error> {
        Ok(Self(copy_data(data).map_err(image_error)?))
    }
}

impl GraphSource for KeptData {
    fn graph_data(&self, _: &Dx, _: &GraphOptions) -> Result<GraphData, Error> {
        copy_data(&self.0).map_err(image_error)
    }
}

/// 画素を複製する。ファイルのパスは含めない。
pub(super) fn copy_data(data: &GraphData) -> Result<GraphData, ImageError> {
    Ok(GraphData {
        image: copy_graph_image(&data.image)?,
        alpha_mask: data.alpha_mask.as_ref().map(copy_base_image).transpose()?,
        file_path: None,
    })
}

/// 内容を戻す処理の範囲と、途中の状態。
pub(crate) struct Restoring<'a> {
    pub(crate) dx: &'a Dx,
    /// 利用者の画像の内容も戻すか。`false`なら、モデルと動画だけを戻す。
    includes_user: bool,
    /// 内容を戻し終えたテクスチャ。複数の画像が共有するテクスチャを、1回だけ戻すために使う。
    done: RefCell<HashSet<*const GraphTexture>>,
}

impl<'a> Restoring<'a> {
    pub(super) fn new(dx: &'a Dx, includes_user: bool) -> Self {
        Self {
            dx,
            includes_user,
            done: RefCell::default(),
        }
    }

    /// `texture`の内容を、作成元から戻す。作成元がなければ、何もしない。
    pub(super) fn restore(&self, texture: &Rc<GraphTexture>) -> Result<(), Error> {
        // 作成元の処理は利用者のコードを呼ぶことがあるため、借用を残さない。
        let contents = texture.contents.borrow().clone();
        if !(self.includes_user || contents.is_library)
            || !self.done.borrow_mut().insert(Rc::as_ptr(texture))
        {
            return Ok(());
        }
        let whole = (contents.whole.as_ref())
            .map(|whole| self.whole_surfaces(texture, whole))
            .transpose();
        if whole.is_err() && !self.dx.enter().graphics.recovery.is_restoring() {
            // 今の内容が残っているので、変えない。
            return whole.map(drop);
        }
        // デバイスを作り直した後なら、全体の作成元を使えなくても、一部に書き込んだ画素は戻す。
        let (whole, result) = match whole {
            Ok(whole) => (whole, Ok(())),
            Err(error) => (None, Err(error)),
        };
        let surfaces = match &contents.part {
            Some(part) => Some(with_part(texture, whole, part).map_err(image_error)?),
            None => whole,
        };
        if let Some(surfaces) = surfaces {
            let graphics = self.dx.enter().graphics.get()?;
            // このテクスチャを使う、先に呼ばれた描画を済ませる。
            graphics.render_vertex()?;
            if texture.transfer(&graphics, &surfaces, (0, 0), texture.rect())? {
                texture.finish(&graphics)?;
            }
        }
        result
    }

    fn whole_surfaces(&self, texture: &GraphTexture, whole: &Whole) -> Result<Surfaces, Error> {
        let data = whole.source.graph_data(self.dx, &whole.options)?;
        data.check_alpha_mask()?;
        if (data.image.width(), data.image.height()) != (texture.width, texture.height) {
            let reason = "画像の作成元の大きさが、作ったときと違います";
            return Err(CoreError::invalid_argument("source", reason).into());
        }
        let options = GraphOptions {
            cube_map: texture.cube_map,
            draw_valid: None,
            ..whole.options.clone()
        };
        Surfaces::for_texture(data.image, data.alpha_mask, &options, texture.format)
            .map_err(image_error)
    }
}

/// `whole`に`part`の画素を重ねた、ミップマップのない画素を作る。`whole`がなければ、すべての成分が0の画素に重ねる。
fn with_part(
    texture: &GraphTexture,
    whole: Option<Surfaces>,
    part: &PartPixels,
) -> Result<Surfaces, ImageError> {
    let TextureFormat::Normal(color_data) = texture.format else {
        return Err(ImageError::UnsupportedFormat);
    };
    let size = (texture.width, texture.height);
    let mut surfaces = Surfaces::zero(texture.format, size, 1, texture.cube_map)?;
    let (width, pixel_byte) = (texture.width as usize, color_data.pixel_byte());
    for (surface, ((dest, pitch), part_pixels)) in
        surfaces.levels.iter_mut().zip(&part.surfaces).enumerate()
    {
        let whole = whole
            .as_ref()
            .map(|whole| &whole.levels[surface * whole.mip_map_count as usize]);
        for (y, row) in dest.chunks_exact_mut(*pitch).enumerate() {
            if let Some((data, pitch)) = whole {
                row.copy_from_slice(&data[y * pitch..][..row.len()]);
            }
            let start = y * width;
            let pixels = part_pixels[start * pixel_byte..].chunks_exact(pixel_byte);
            for ((dest, pixel), written) in row
                .chunks_exact_mut(pixel_byte)
                .zip(pixels)
                .zip(&part.written[start..])
            {
                if *written {
                    dest.copy_from_slice(pixel);
                }
            }
        }
    }
    Ok(surfaces)
}

impl GraphTexture {
    /// 全体の内容を作った`source`を記録する。前の記録は捨てる。
    pub(super) fn set_source(&self, source: Rc<dyn GraphSource>, options: &GraphOptions) {
        let is_library = self.contents.borrow().is_library;
        let old = self.contents.replace(Contents {
            whole: Some(Whole {
                source,
                options: options.clone(),
            }),
            part: None,
            is_library,
        });
        drop(old);
    }

    /// 利用者がコールバックで内容を戻す設定でも、ライブラリが戻すようにする。
    pub(super) fn set_library(&self) {
        self.contents.borrow_mut().is_library = true;
    }

    /// `surfaces`の`src`からの範囲を、すべての面の`rect`に書き込むことを記録する。条件は`transfer`と同じ。
    ///
    /// 圧縮形式では、一部だけの書き込みができないため、`Error`を返す。
    pub(super) fn record_part(
        &self,
        surfaces: &Surfaces,
        src: (u32, u32),
        rect: Rect,
    ) -> Result<(), ImageError> {
        let TextureFormat::Normal(color_data) = self.format else {
            return Err(ImageError::UnsupportedFormat);
        };
        let pixel_byte = color_data.pixel_byte();
        let (width, height) = (self.width as usize, self.height as usize);
        let surface_num = if self.cube_map {
            CUBE_MAP_SURFACE_NUM
        } else {
            1
        };
        let mut contents_ref = self.contents.borrow_mut();
        let contents = &mut *contents_ref;
        let part = match &mut contents.part {
            Some(part) => part,
            part => part.insert(Rc::new(PartPixels::new(
                surface_num,
                width * height,
                pixel_byte,
            )?)),
        };
        // 共有していない値にしたので、必ず書き込める。
        let Some(part) = PartPixels::make_mut(part, pixel_byte)? else {
            return Ok(());
        };
        let columns = rect.left as usize..rect.right as usize;
        for (row, y) in (rect.top as usize..rect.bottom as usize).enumerate() {
            let start = y * width;
            let range = start + columns.start..start + columns.end;
            for (surface, dest) in part.surfaces.iter_mut().enumerate() {
                let (data, pitch) = &surfaces.levels[surface * surfaces.mip_map_count as usize];
                let from = (src.1 as usize + row) * pitch + src.0 as usize * pixel_byte;
                let dest = &mut dest[range.start * pixel_byte..range.end * pixel_byte];
                dest.copy_from_slice(&data[from..][..dest.len()]);
            }
            let written = &mut part.written[range];
            part.left -= written.iter().filter(|written| !**written).count();
            written.fill(true);
        }
        // 残っていない画素のために、ファイルを読み直さない。
        let old = (part.left == 0).then(|| contents.whole.take());
        // 利用者の作成元の破棄が`Dx`の関数を呼ぶことがあるため、先に借用を手放す。
        drop(contents_ref);
        drop(old);
        Ok(())
    }
}
