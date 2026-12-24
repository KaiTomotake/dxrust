//! 周りの画素を使うフィルター。計算は`shaders/filter_spatial.hlsl`にある。
//!
//! 分割した画像では、隣の画像の色が混ざらないように、先に必要な範囲を作業用のテクスチャに写す。
//! そのテクスチャの端が画像の端になるので、画像の外側は、最も近い端の画素とみなされる。

use std::rc::Rc;

use dxrust_core::{
    ChannelType,
    ColorData,
    ColorU8,
    Error as CoreError,
    ImageError,
    TextureFormat,
    math::MatrixD,
};

use super::{
    super::{
        Graphics,
        batch::EffectConstants,
        device::FeatureLevel,
        graph::{Graph, GraphResource, GraphTexture},
        screen::ZBuffer,
        shader::{EffectFile, EffectShader},
        state::DrawMode,
    },
    Dest,
    DownScaleDiv,
    GaussPixelWidth,
    GraphFilter,
    GraphFilterBltBlendMode,
    Pass,
    Region,
    SubTexture,
    Work,
    check_not_cube_map,
    clip,
    edges,
    image_error,
    offset,
    work_channel_type,
};
use crate::{Error, Rect, app::Inner};

/// `BILATERAL_BLUR`で、1つの向きに使う画素の数。
const BILATERAL_REACH: u32 = 4;
/// `BICUBIC`で、左上側と右下側に使う画素の数。
const BICUBIC_REACH: u32 = 2;
/// `LANCZOS3`で、左上側と右下側に使う画素の数。
const LANCZOS3_REACH: u32 = 3;
/// `SSAO_BLUR`で、1つの向きに使う画素の数。
const SSAO_BLUR_REACH: u32 = 2;

/// `filter_spatial.hlsl`の処理の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Gauss(GaussPixelWidth),
    DownScale(DownScaleDiv),
    BilateralBlur,
    Bicubic,
    Lanczos3,
    Ssao,
    SsaoBlur,
    SsaoMix,
}

impl Kind {
    fn shader(self, premul_alpha: bool) -> EffectShader {
        use FeatureLevel::{Level9_1, Level9_3, Level10_0};
        let (define, min_feature_level) = match self {
            // 値は、読む位置の組の数。
            Self::Gauss(GaussPixelWidth::Pixel8) => ("GAUSS 4", Level9_1),
            Self::Gauss(GaussPixelWidth::Pixel16) => ("GAUSS 8", Level9_1),
            Self::Gauss(GaussPixelWidth::Pixel32) => ("GAUSS 16", Level9_1),
            // 値は、読む回数。
            Self::DownScale(DownScaleDiv::Div1 | DownScaleDiv::Div2) => ("DOWN_SCALE 1", Level9_1),
            Self::DownScale(DownScaleDiv::Div4) => ("DOWN_SCALE 4", Level9_1),
            Self::DownScale(DownScaleDiv::Div8) => ("DOWN_SCALE 16", Level9_1),
            Self::BilateralBlur => ("BILATERAL_BLUR", Level10_0),
            Self::Bicubic => ("BICUBIC", Level9_1),
            Self::Lanczos3 => ("LANCZOS3", Level9_3),
            Self::Ssao => ("SSAO", ZBuffer::READABLE_LEVEL),
            Self::SsaoBlur => ("SSAO_BLUR", ZBuffer::READABLE_LEVEL),
            Self::SsaoMix => ("SSAO_MIX", ZBuffer::READABLE_LEVEL),
        };
        EffectShader {
            file: EffectFile::FilterSpatial,
            define,
            premul_alpha,
            min_feature_level,
        }
    }

    /// 書き込まない画素がなく、1つの画像だけを読む計算。
    fn pass(self, premul_alpha: bool, constants: &[[f32; 4]]) -> Pass {
        let mut all = EffectConstants::default();
        all[..constants.len()].copy_from_slice(constants);
        Pass {
            shader: self.shader(premul_alpha),
            constants: all,
            sub_texture: None,
            sub_sampler: None,
            draw_mode: match self {
                Self::Gauss(_) | Self::DownScale(_) => DrawMode::Bilinear,
                _ => DrawMode::Nearest,
            },
            discards: false,
        }
    }
}

/// このファイルのフィルターが使う、すべてのシェーダー。
#[cfg(feature = "testing")]
pub(in super::super) fn shaders() -> impl Iterator<Item = EffectShader> {
    use Kind::*;
    [
        Gauss(GaussPixelWidth::Pixel8),
        Gauss(GaussPixelWidth::Pixel16),
        Gauss(GaussPixelWidth::Pixel32),
        DownScale(DownScaleDiv::Div2),
        DownScale(DownScaleDiv::Div4),
        DownScale(DownScaleDiv::Div8),
        BilateralBlur,
        Bicubic,
        Lanczos3,
        Ssao,
        SsaoBlur,
        SsaoMix,
    ]
    .into_iter()
    .map(|kind| kind.shader(false))
    .chain([BilateralBlur.shader(true)])
}

/// 引数を確かめたフィルター。
pub(super) enum Filter {
    Gauss {
        pixel_width: GaussPixelWidth,
        weights: Vec<f32>,
    },
    DownScale(DownScaleDiv),
    BilateralBlur {
        premul_alpha: bool,
    },
    /// 指定した範囲を、`size`の大きさにする。
    Scale {
        kind: Kind,
        reach: u32,
        size: (u32, u32),
    },
    Ssao(Box<Ssao>),
}

/// `GraphFilter::Ssao`の計算に使う値。
pub(super) struct Ssao {
    color: Rc<GraphTexture>,
    /// `color`のうち、使う範囲。
    color_area: Rect,
    z_buffer: SubTexture,
    to_view: [[f32; 4]; 4],
    to_pixel: [[f32; 4]; 4],
    kernel_radius: f32,
    min_distance: f32,
    max_distance: f32,
    strength: f32,
    distance_scale: f32,
    occlusion_color: [f32; 3],
    occlusion_power: f32,
}

fn invalid(reason: &'static str) -> Error {
    CoreError::invalid_argument("filter", reason).into()
}

fn invalid_depth(reason: &'static str) -> Error {
    CoreError::invalid_argument("color_with_depth", reason).into()
}

/// 中央の画素と、そこから両側に2画素ずつの組の重み。すべての画素の重みの合計は1になる。
fn gauss_weights(pixel_width: GaussPixelWidth, param: u32) -> Vec<f32> {
    let num = match pixel_width {
        GaussPixelWidth::Pixel8 => 4,
        GaussPixelWidth::Pixel16 => 8,
        GaussPixelWidth::Pixel32 => 16,
    };
    // 0で割らないようにする。
    let variance = (f64::from(param) / 100.0).max(1e-10);
    let weights: Vec<f64> = (0..num)
        .map(|index| (-0.5 * f64::from(index * index) / variance).exp())
        .collect();
    let total = weights[0] + 2.0 * weights[1..].iter().sum::<f64>();
    weights
        .iter()
        .map(|weight| (weight / total) as f32)
        .collect()
}

/// 行列を、行ごとの4つの値にする。`f32`で表せない値があれば`None`を返す。
fn rows(matrix: &MatrixD) -> Option<[[f32; 4]; 4]> {
    let rows = matrix.m.map(|row| row.map(|value| value as f32));
    let finite = rows.iter().flatten().all(|value| value.is_finite());
    finite.then_some(rows)
}

/// 引数を確かめる。
pub(super) fn filter(
    filter: &GraphFilter,
    inner: &Inner,
    graphics: &Graphics,
    source: &GraphResource,
) -> Result<Filter, Error> {
    let check = |kind: Kind| kind.shader(false).check(graphics.device.feature_level);
    let scale = |kind, reach, width, height| {
        if width == 0 || height == 0 {
            return Err(invalid(
                "拡大か縮小の後の大きさは、1以上でなければなりません",
            ));
        }
        check(kind)?;
        Ok(Filter::Scale {
            kind,
            reach,
            size: (width, height),
        })
    };
    let filter = match *filter {
        GraphFilter::Gauss { pixel_width, param } => Filter::gauss(pixel_width, param),
        GraphFilter::DownScale { div } => Filter::DownScale(div),
        GraphFilter::BilateralBlur { premul_alpha } => {
            check(Kind::BilateralBlur)?;
            Filter::BilateralBlur { premul_alpha }
        }
        GraphFilter::BicubicScale { width, height } => {
            scale(Kind::Bicubic, BICUBIC_REACH, width, height)?
        }
        GraphFilter::Lanczos3Scale { width, height } => {
            scale(Kind::Lanczos3, LANCZOS3_REACH, width, height)?
        }
        GraphFilter::Ssao {
            ref color_with_depth,
            kernel_radius,
            min_distance,
            max_distance,
            strength,
            occlusion_color: ColorU8 { b, g, r, .. },
            occlusion_power,
        } => {
            let values = [
                kernel_radius,
                min_distance,
                max_distance,
                strength,
                occlusion_power,
            ];
            if !values.iter().all(|value| value.is_finite()) {
                return Err(invalid(
                    "半径、距離、強さ、累乗の指数は、有限の値でなければなりません",
                ));
            }
            if occlusion_power < 0.0 {
                return Err(invalid("累乗の指数は、0以上でなければなりません"));
            }
            let (color, depth) = depth_graph(color_with_depth, inner, source)?;
            check(Kind::Ssao)?;
            let Some(depth_view) = depth.shader_view else {
                return Err(invalid_depth("マルチサンプルのZバッファは使えません"));
            };
            let size = (color.texture.width, color.texture.height);
            let camera = inner
                .graphics
                .transform(|transform| {
                    let camera = transform.view_to_pixel(size, graphics.device.reversed_z)?;
                    let distance_scale = (1.0 / camera.depth_range) as f32;
                    let to_view = rows(&camera.inverse)?;
                    let to_pixel = rows(&camera.matrix)?;
                    distance_scale
                        .is_normal()
                        .then_some((to_view, to_pixel, distance_scale))
                })
                .ok_or_else(|| {
                    invalid("現在のカメラの設定では、Zバッファの値から位置を求められません")
                })?;
            let (to_view, to_pixel, distance_scale) = camera;
            Filter::Ssao(Box::new(Ssao {
                color: Rc::clone(&color.texture),
                color_area: color.area.pixels,
                z_buffer: SubTexture::Depth(depth_view),
                to_view,
                to_pixel,
                kernel_radius,
                min_distance,
                max_distance,
                strength,
                distance_scale,
                occlusion_color: [r, g, b].map(|value| f32::from(value) / 255.0),
                occlusion_power,
            }))
        }
        _ => unreachable!("画素ごとのフィルターは、`color::pass`が処理する"),
    };
    Ok(filter)
}

/// `graph`と、そのZバッファを返す。`source`と一緒に使えなければ`Error`を返す。
fn depth_graph<'a>(
    graph: &'a Graph,
    inner: &Inner,
    source: &GraphResource,
) -> Result<(&'a GraphResource, ZBuffer), Error> {
    let graph = graph.get(inner)?;
    check_not_cube_map("color_with_depth", graph)?;
    if graph.size() != source.size() {
        return Err(invalid_depth("元の画像と同じ大きさでなければなりません"));
    }
    let z_buffer = graph
        .texture
        .screen
        .as_ref()
        .and_then(|screen| screen.z_buffer())
        .ok_or_else(|| invalid_depth("Zバッファを持つ画像ではありません"))?;
    Ok((graph, z_buffer))
}

/// 1つの軸で、`start`から長さ`length`の範囲を、`position`から長さ`size`の範囲に拡大か縮小をして写すときの、読む範囲と書き込む範囲を返す。
///
/// 書き込むのは、`dest_size`の内側で、画素の中心が`source_size`の内側に当たる画素。なければ`None`を返す。
/// 1画素だけなら、読む範囲は、その中心の周りの1画素分にする。広い範囲を`f32`で補間して、中心の位置がずれるのを防ぐ。
fn scale_axis(
    (start, length): (i32, u32),
    source_size: u32,
    (position, size): (i32, u32),
    dest_size: u32,
) -> Option<([f64; 2], (i32, i32))> {
    let (start, length, source_size) = (
        i128::from(start),
        i128::from(length),
        i128::from(source_size),
    );
    let (position, size) = (i128::from(position), i128::from(size));
    // `index`番目の画素の中心は、`start + (index + 0.5) * length / size`に当たる。
    // これが`edge`以上になる、最初の`index`。
    let first_from = |edge: i128| {
        let numerator = 2 * size * (edge - start) - length;
        -(-numerator).div_euclid(2 * length)
    };
    let first = first_from(0).max(0).max(-position);
    let last = first_from(source_size)
        .min(size)
        .min(i128::from(dest_size) - position);
    if first >= last {
        return None;
    }
    // `index + half / 2`番目の画素の位置。
    let source = |index: i128, half: i128| {
        (2 * start * size + (2 * index + half) * length) as f64 / (2 * size) as f64
    };
    let source = if last - first == 1 {
        let center = source(first, 1);
        [center - 0.5, center + 0.5]
    } else {
        // 両端の画素の中心が画像の内側にあるので、範囲は画像の3倍の広さに収まる。
        [source(first, 0), source(last, 0)]
    };
    // 書き込み先の内側に収まるので、`i32`で表せる。
    Some((
        source,
        ((position + first) as i32, (position + last) as i32),
    ))
}

/// `rect`の4辺を`x`と`y`だけ広げる。`bounds`の外側は除く。
fn expand(rect: Rect, x: u32, y: u32, bounds: Rect) -> Rect {
    let (x, y) = (x as i32, y as i32);
    Rect::new(
        (rect.left - x).max(bounds.left),
        (rect.top - y).max(bounds.top),
        (rect.right + x).min(bounds.right),
        (rect.bottom + y).min(bounds.bottom),
    )
}

/// テクスチャの大きさと、隣の画素までのテクスチャの座標の差。
fn texture_size(texture: &GraphTexture) -> [f32; 4] {
    let (width, height) = (texture.width as f32, texture.height as f32);
    [width, height, 1.0 / width, 1.0 / height]
}

/// フィルターの元の画像。
pub(super) struct Source<'a> {
    pub(super) texture: &'a Rc<GraphTexture>,
    /// `texture`のうち、画像が使う範囲。
    pub(super) area: Rect,
}

impl Filter {
    pub(super) fn gauss(pixel_width: GaussPixelWidth, param: u32) -> Self {
        Self::Gauss {
            pixel_width,
            weights: gauss_weights(pixel_width, param),
        }
    }

    /// `source`の画像の座標での`rect`を、`dest_size`の書き込み先の`position`に書き込むときの、読む範囲と書き込む範囲を返す。
    /// 書き込む画素がなければ`None`を返す。
    pub(super) fn region(
        &self,
        rect: Rect,
        source_size: (u32, u32),
        position: (i32, i32),
        dest_size: (u32, u32),
    ) -> Option<Region> {
        match *self {
            Self::DownScale(div) => {
                let div = div.value();
                let (source, dest) = down_scale(rect, source_size, position, dest_size, div)?;
                Some(Region {
                    source: source.map(f64::from),
                    dest,
                })
            }
            Self::Scale {
                size: (width, height),
                ..
            } => {
                let ([left, right], (dest_left, dest_right)) = scale_axis(
                    (rect.left, rect.width()),
                    source_size.0,
                    (position.0, width),
                    dest_size.0,
                )?;
                let ([top, bottom], (dest_top, dest_bottom)) = scale_axis(
                    (rect.top, rect.height()),
                    source_size.1,
                    (position.1, height),
                    dest_size.1,
                )?;
                Some(Region {
                    source: [left, top, right, bottom],
                    dest: Rect::new(dest_left, dest_top, dest_right, dest_bottom),
                })
            }
            _ => clip(rect, source_size, position, dest_size)
                .map(|(rect, position)| Region::same_size(rect, position)),
        }
    }
}

/// `div`×`div`画素を2×2画素ずつに分けた組の中心までの、範囲の中心からのテクスチャの座標の差。
///
/// 縮小しなければ、中心だけにする。
fn down_scale_samples(div: DownScaleDiv, texture: &GraphTexture) -> Vec<[f32; 4]> {
    let [_, _, width, height] = texture_size(texture);
    // 1つの軸の、組の数。
    let num = (div.value() / 2).max(1);
    let distance = |index: u32| (index * 2) as f32 - (num - 1) as f32;
    (0..num * num)
        .map(|index| {
            let [x, y] = [index % num, index / num].map(distance);
            [x * width, y * height, 0.0, 0.0]
        })
        .collect()
}

/// `rect`を左上から`div`×`div`画素ずつに分けた範囲のうち、全体が画像の内側にあり、書き込み先に収まる範囲を返す。
fn down_scale(
    rect: Rect,
    source_size: (u32, u32),
    position: (i32, i32),
    dest_size: (u32, u32),
    div: u32,
) -> Option<([i32; 4], Rect)> {
    let axis = |start: i32, length: u32, size: u32, position: i32, dest_size: u32| {
        let (start, position, div) = (i64::from(start), i64::from(position), i64::from(div));
        // `start + index * div`が0以上になる、最初の`index`。
        let first = (-start.div_euclid(div)).max(0).max(-position);
        let last = i64::from(length)
            .min(i64::from(size) - start)
            .div_euclid(div)
            .min(i64::from(dest_size) - position);
        // 画像の内側に収まるので、`i32`で表せる。
        (first < last).then_some((
            [start + first * div, start + last * div].map(|value| value as i32),
            [position + first, position + last].map(|value| value as i32),
        ))
    };
    let ([left, right], [dest_left, dest_right]) = axis(
        rect.left,
        rect.width(),
        source_size.0,
        position.0,
        dest_size.0,
    )?;
    let ([top, bottom], [dest_top, dest_bottom]) = axis(
        rect.top,
        rect.height(),
        source_size.1,
        position.1,
        dest_size.1,
    )?;
    let dest = Rect::new(dest_left, dest_top, dest_right, dest_bottom);
    Some(([left, top, right, bottom], dest))
}

impl Graphics {
    /// `source`の`region.source`に`filter`を掛け、`dest`の`region.dest`に書き込む。座標は、それぞれのテクスチャの座標。
    ///
    /// 先に`resolve_target`を呼ぶ。`cleared`があれば、結果を書き込む前に、`source`のその範囲を透明な黒にする。
    pub(super) fn draw_spatial(
        &self,
        filter: &Filter,
        source: &Source<'_>,
        region: Region,
        dest: &Dest,
        cleared: Option<Rect>,
        blend_mode: GraphFilterBltBlendMode,
    ) -> Result<(), Error> {
        match filter {
            Filter::Gauss {
                pixel_width,
                weights,
            } => self.draw_gauss(*pixel_width, weights, source, region, dest, blend_mode),
            Filter::DownScale(div) => {
                let pass =
                    Kind::DownScale(*div).pass(false, &down_scale_samples(*div, source.texture));
                let Some(cleared) = cleared else {
                    return self.draw_filter(source.texture, region, dest, &pass, blend_mode);
                };
                // 結果を書き込む範囲が元の範囲と重なるので、先に結果をすべて求める。
                // `draw_filter`と同じ丸め方にするため、書き込み先と同じ型にする。
                let channel_type = work_channel_type(source.texture.format).map_err(image_error)?;
                let (width, height) = (region.dest.width(), region.dest.height());
                let work = self.filter_work(Work::Dest, width, height, channel_type)?;
                self.draw_to_work(&work, source.texture, region, &pass)?;
                source
                    .texture
                    .fill_rect(self, cleared, ColorU8::new(0, 0, 0, 0))?;
                self.blt(
                    &work,
                    work.rect(),
                    source.texture,
                    (region.dest.left, region.dest.top),
                )
            }
            Filter::BilateralBlur { premul_alpha } => {
                let (texture, region) = self.isolate(source, region, BILATERAL_REACH)?;
                let constants = [texture_size(&texture)];
                let pass = Kind::BilateralBlur.pass(*premul_alpha, &constants);
                self.draw_filter(&texture, region, dest, &pass, blend_mode)
            }
            Filter::Scale { kind, reach, .. } => {
                let (texture, region) = self.isolate(source, region, *reach)?;
                let [width, height, pixel_width, pixel_height] = texture_size(&texture);
                let constants = [
                    [width, height, 0.0, 0.0],
                    [pixel_width, pixel_height, 0.0, 0.0],
                ];
                let pass = kind.pass(false, &constants);
                self.draw_filter(&texture, region, dest, &pass, blend_mode)
            }
            Filter::Ssao(ssao) => self.draw_ssao(ssao, source, region, dest, blend_mode),
        }
    }

    /// `source`の`region.source`を、`region.dest`の大きさの、途中の値のための作業用のテクスチャに描く。
    fn draw_middle(
        &self,
        work: Work,
        source: &GraphTexture,
        region: Region,
        pass: &Pass,
    ) -> Result<Rc<GraphTexture>, Error> {
        let (width, height) = (region.dest.width(), region.dest.height());
        let work = self.middle_work(work, width, height, source.format)?;
        self.draw_to_work(&work, source, region, pass)?;
        Ok(work)
    }

    /// `source`の`region.source`を、作業用のテクスチャ`work`の全体に描く。
    fn draw_to_work(
        &self,
        work: &GraphTexture,
        source: &GraphTexture,
        region: Region,
        pass: &Pass,
    ) -> Result<(), Error> {
        let screen = work
            .screen
            .as_ref()
            .ok_or(image_error(ImageError::UnsupportedFormat))?;
        let region = Region {
            dest: work.rect(),
            ..region
        };
        self.draw_pass(
            source,
            region,
            screen,
            pass,
            GraphFilterBltBlendMode::NoBlend,
        )
    }

    /// `format`の画像の計算の途中の値を入れる、作業用のテクスチャを返す。
    ///
    /// 途中の値を8ビットに丸めると誤差が積み重なるので、できれば16ビットにする。
    fn middle_work(
        &self,
        work: Work,
        width: u32,
        height: u32,
        format: TextureFormat,
    ) -> Result<Rc<GraphTexture>, Error> {
        let channel_type = match format {
            TextureFormat::Normal(ColorData::Channels(format)) => format.channel_type(),
            _ => ChannelType::U8,
        };
        if matches!(channel_type, ChannelType::F16 | ChannelType::F32) {
            return self.filter_work(work, width, height, channel_type);
        }
        match self.filter_work(work, width, height, ChannelType::U16) {
            Err(Error::Core(CoreError::Image(ImageError::UnsupportedFormat))) => {
                self.filter_work(work, width, height, ChannelType::U8)
            }
            result => result,
        }
    }

    /// `region.source`とその周りの`reach`画素を読んでも、`source`の画像の範囲の外を読まないテクスチャと、その座標での`region`を返す。
    fn isolate(
        &self,
        source: &Source<'_>,
        region: Region,
        reach: u32,
    ) -> Result<(Rc<GraphTexture>, Region), Error> {
        if source.area == source.texture.rect() {
            return Ok((Rc::clone(source.texture), region));
        }
        let [left, top, right, bottom] = region.source;
        // 縮小すると、範囲の端が画像の外に出ることがある。画素の中心は、必ず画像の内側にある。
        let used = Rect::new(
            left.floor() as i32,
            top.floor() as i32,
            right.ceil() as i32,
            bottom.ceil() as i32,
        );
        let used = expand(used, reach, reach, source.area);
        let work = self.middle_work(
            Work::Second,
            used.width(),
            used.height(),
            source.texture.format,
        )?;
        self.blt(source.texture, used, &work, (0, 0))?;
        let (x, y) = (f64::from(used.left), f64::from(used.top));
        let region = Region {
            source: [left - x, top - y, right - x, bottom - y],
            ..region
        };
        Ok((work, region))
    }

    fn draw_gauss(
        &self,
        pixel_width: GaussPixelWidth,
        weights: &[f32],
        source: &Source<'_>,
        region: Region,
        dest: &Dest,
        blend_mode: GraphFilterBltBlendMode,
    ) -> Result<(), Error> {
        // 中央から最も遠い画素までの距離。
        let reach = (weights.len() as u32 - 1) * 2;
        let pass = |[x, y]: [f32; 2]| {
            let mut constants = [[0.0; 4]; 16];
            for (index, (values, &weight)) in constants.iter_mut().zip(weights).enumerate() {
                // 2画素の境界までの距離。
                let distance = 2.0 * index as f32 - 0.5;
                *values = [x * distance, y * distance, weight, 0.0];
            }
            Kind::Gauss(pixel_width).pass(false, &constants)
        };
        let (texture, region) = self.isolate(source, region, reach)?;
        let [left, top, right, bottom] = region.source;
        // 縦にぼかすときに使う、上下の画素も求める。
        let rect = Rect::new(left as i32, top as i32, right as i32, bottom as i32);
        let used = expand(rect, 0, reach, texture.rect());
        let horizontal = pass([1.0 / texture.width as f32, 0.0]);
        let work = self.draw_middle(
            Work::First,
            &texture,
            Region::same_size(used, (0, 0)),
            &horizontal,
        )?;
        let vertical = pass([0.0, 1.0 / work.height as f32]);
        let region = Region {
            source: edges(offset(rect, -used.left, -used.top)),
            ..region
        };
        self.draw_filter(&work, region, dest, &vertical, blend_mode)
    }

    fn draw_ssao(
        &self,
        ssao: &Ssao,
        source: &Source<'_>,
        region: Region,
        dest: &Dest,
        blend_mode: GraphFilterBltBlendMode,
    ) -> Result<(), Error> {
        let [left, top, right, bottom] = region.source.map(|value| value as i32);
        let rect = Rect::new(left, top, right, bottom);
        // 法線の画像の座標から、`color`の座標までの差。
        let color_x = ssao.color_area.left - source.area.left;
        let color_y = ssao.color_area.top - source.area.top;

        // ぼかすときに使う、周りの画素も求める。
        let used = expand(rect, SSAO_BLUR_REACH, SSAO_BLUR_REACH, source.area);
        let [width, height, ..] = texture_size(source.texture);
        let last = [ssao.color_area.right - 1, ssao.color_area.bottom - 1];
        let mut constants = [[0.0; 4]; 12];
        constants[..4].copy_from_slice(&ssao.to_view);
        constants[4..8].copy_from_slice(&ssao.to_pixel);
        constants[8..].copy_from_slice(&[
            [color_x as f32, color_y as f32, width, height],
            [
                ssao.color_area.left as f32,
                ssao.color_area.top as f32,
                last[0] as f32,
                last[1] as f32,
            ],
            [
                ssao.kernel_radius,
                ssao.min_distance,
                ssao.max_distance,
                ssao.strength,
            ],
            [ssao.distance_scale, 0.0, 0.0, 0.0],
        ]);
        let pass = Pass {
            sub_texture: Some(ssao.z_buffer.clone()),
            ..Kind::Ssao.pass(false, &constants)
        };
        let bright = self.draw_middle(
            Work::First,
            source.texture,
            Region::same_size(used, (0, 0)),
            &pass,
        )?;

        let pass = Kind::SsaoBlur.pass(false, &[texture_size(&bright)]);
        let blurred = self.draw_middle(
            Work::Second,
            &bright,
            Region::same_size(offset(rect, -used.left, -used.top), (0, 0)),
            &pass,
        )?;

        let [red, green, blue] = ssao.occlusion_color;
        let [width, height, ..] = texture_size(&blurred);
        let constants = [
            [red, green, blue, ssao.occlusion_power],
            [
                width,
                height,
                (left + color_x) as f32,
                (top + color_y) as f32,
            ],
        ];
        let pass = Pass {
            sub_texture: Some(SubTexture::Graph(Rc::clone(&ssao.color))),
            ..Kind::SsaoMix.pass(false, &constants)
        };
        let region = Region {
            source: edges(blurred.rect()),
            ..region
        };
        self.draw_filter(&blurred, region, dest, &pass, blend_mode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GraphicsError;

    #[test]
    fn 拡大と縮小では画素の中心が画像の内側に当たる画素だけを書き込む() {
        // 同じ大きさ。
        assert_eq!(
            scale_axis((2, 5), 10, (3, 5), 20),
            Some(([2.0, 7.0], (3, 8)))
        );
        // 2倍。左右にはみ出す。-1から11を24画素にするので、内側に当たるのは2番目から21番目まで。
        assert_eq!(
            scale_axis((-1, 12), 10, (0, 24), 50),
            Some(([0.0, 10.0], (2, 22)))
        );
        // 2分の1。-1から11を6画素にすると、中心は0、2、4、6、8、10になる。0は内側、10は外側である。
        assert_eq!(
            scale_axis((-1, 12), 10, (0, 6), 50),
            Some(([-1.0, 9.0], (0, 5)))
        );
        // 書き込み先からはみ出す。
        assert_eq!(
            scale_axis((0, 10), 10, (-3, 20), 8),
            Some(([1.5, 5.5], (0, 8)))
        );
        // 1画素だけなら、中心の周りの1画素分になる。
        assert_eq!(
            scale_axis((-1, 12), 10, (0, 1), 50),
            Some(([4.5, 5.5], (0, 1)))
        );
        assert_eq!(
            scale_axis((i32::MIN + 1, u32::MAX - 1), 10, (3, 1), 8),
            Some(([-0.5, 0.5], (3, 4)))
        );
        // 残らない。
        for (range, dest) in [
            ((10, 5), (0, 5)),
            ((-5, 5), (0, 5)),
            ((0, 10), (8, 5)),
            ((0, 10), (-5, 5)),
            // 1画素の中心が、画像の外の10に当たる。
            ((0, 20), (0, 1)),
        ] {
            assert_eq!(scale_axis(range, 10, dest, 8), None, "{range:?} {dest:?}");
        }
        // 端の値でもあふれない。
        let (min, max) = (i32::MIN, i32::MAX);
        assert_eq!(scale_axis((max, 1), 10, (min, u32::MAX), 8), None);
        let ([start, end], dest) =
            scale_axis((min, u32::MAX), 16384, (min, u32::MAX), 16384).unwrap();
        assert_eq!(([start, end], dest), ([0.0, 16384.0], (0, 16384)));
        assert!(scale_axis((min, u32::MAX), 1, (0, 1), 1).is_none());
        assert!(scale_axis((0, 1), 1, (min, u32::MAX), 16384).is_some());
    }

    #[test]
    fn 縮小では全体が画像の内側にある組だけを書き込む() {
        let run = |rect: [i32; 4], position, div| {
            let [left, top, right, bottom] = rect;
            let rect = Rect::new(left, top, right, bottom);
            down_scale(rect, (20, 16), position, (8, 6), div)
        };
        assert_eq!(
            run([1, 0, 14, 9], (2, 1), 4),
            Some(([1, 0, 13, 8], Rect::new(2, 1, 5, 3)))
        );
        // 左上がはみ出す。
        assert_eq!(
            run([-5, -4, 20, 16], (0, 0), 4),
            Some(([3, 0, 19, 16], Rect::new(2, 1, 6, 5)))
        );
        // 書き込み先からはみ出す。
        assert_eq!(
            run([0, 0, 20, 16], (-1, 4), 2),
            Some(([2, 0, 18, 4], Rect::new(0, 4, 8, 6)))
        );
        for (rect, position) in [
            ([0, 0, 7, 16], (0, 0)),
            ([0, 0, 20, 7], (0, 0)),
            ([13, 0, 40, 16], (0, 0)),
            ([-1, 0, 7, 16], (0, 0)),
            ([0, 0, 20, 16], (8, 0)),
            ([0, 0, 20, 16], (0, -2)),
        ] {
            assert_eq!(run(rect, position, 8), None, "{rect:?} {position:?}");
        }
        let (min, max) = (i32::MIN, i32::MAX);
        assert_eq!(run([min, min, max, max], (max, max), 8), None);
        assert_eq!(run([max - 1, 0, max, 16], (min, min), 1), None);
        assert_eq!(
            run([min, min, 0, 0], (min, min), 1),
            None,
            "画像の左上の外側"
        );
    }

    #[test]
    fn 機能レベルが足りないフィルターを拒否する() {
        use FeatureLevel::*;
        let levels = [
            Level9_1, Level9_2, Level9_3, Level10_0, Level10_1, Level11_0,
        ];
        for (kind, required) in [
            (Kind::Gauss(GaussPixelWidth::Pixel32), Level9_1),
            (Kind::DownScale(DownScaleDiv::Div8), Level9_1),
            (Kind::Bicubic, Level9_1),
            (Kind::Lanczos3, Level9_3),
            (Kind::BilateralBlur, Level10_0),
            (Kind::Ssao, Level10_0),
        ] {
            for level in levels {
                let expected = if level < required {
                    Err(GraphicsError::UnsupportedFeatureLevel { required })
                } else {
                    Ok(())
                };
                assert_eq!(kind.shader(false).check(level), expected, "{kind:?}");
            }
        }
    }
}
