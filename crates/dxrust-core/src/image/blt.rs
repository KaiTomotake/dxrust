use super::{BaseImage, BaseImageRef, Format, ImageData, ImageDataMut, ImageError};
use crate::{
    ColorData,
    ColorU8,
    Rect,
    color::{Component, max_of, rescale},
};

/// 成分のビット幅を減らすときに、画質の劣化を抑える方法です。
///
/// [`PackedFormat`](crate::PackedFormat)への転送で、ビット幅が減る成分にだけ効果があります。
/// 8ビットを超える成分は、8ビット以下にするとき、先に8ビットに切り捨てます。
#[doc(alias = "SetGraphDataShavedMode")]
#[doc(alias = "DX_SHAVEDMODE_NONE")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ShavedMode {
    /// 下位を切り捨てます。
    #[default]
    None,
    /// 4×4の模様を使って、切り上げる画素を選びます。
    #[doc(alias = "DX_SHAVEDMODE_DITHER")]
    Dither,
    /// 切り捨てた値を、次に転送する画素に加えます。
    #[doc(alias = "DX_SHAVEDMODE_DIFFUS")]
    Diffuse,
}

/// 転送先のアルファをどこから得るかです。
///
/// 転送先がアルファを持たない形式なら、効果はありません。
#[derive(Debug, Clone, Copy, Default)]
pub enum AlphaSource<'a> {
    /// 転送元のアルファ。転送元がアルファを持たない形式なら、不透明にします。
    #[default]
    Source,
    /// 別のイメージの赤の成分。転送元と同じ座標の画素を使います。
    Mask(&'a BaseImageRef<'a>),
    /// 転送元の赤の成分。
    Red,
    /// 転送元がこの色の画素を透明に、ほかを不透明にします。アルファは比べません。
    TransColor(ColorU8),
}

/// [`BaseImage::color_match_blt`]の設定です。
///
/// ```
/// use dxrust_core::{AlphaSource, ColorMatchBltOptions, get_color};
///
/// let options = ColorMatchBltOptions {
///     alpha: AlphaSource::TransColor(get_color(0, 0, 0)),
///     reverse: true,
///     ..Default::default()
/// };
/// ```
#[derive(Debug, Clone, Copy, Default)]
pub struct ColorMatchBltOptions<'a> {
    /// アルファをどこから得るか。
    pub alpha: AlphaSource<'a>,
    /// 転送しない色。転送元がこの色の画素では、転送先を変えません。
    pub trans_color: Option<ColorU8>,
    /// `true`なら、左右を反転して転送します。
    pub reverse: bool,
    /// 画質の劣化を抑える方法。
    pub shaved_mode: ShavedMode,
    /// `true`なら、赤、緑、青を0にして、アルファだけを転送します。
    pub alpha_only: bool,
    /// `true`なら、パレットを持つ形式どうしの転送で、色を合わせずに番号をそのまま転送します。
    ///
    /// このとき、`alpha`と`alpha_only`は無視します。
    pub keep_pal_code: bool,
}

/// 1つの軸で転送する範囲。
#[derive(Debug, Clone, Copy)]
struct Span {
    src: usize,
    dest: usize,
    len: usize,
    reverse: bool,
}

impl Span {
    /// 転送元の`start`から`end`を、`dest`に転送するときの、両方のイメージに収まる範囲。
    fn clip(
        (start, end): (i32, i32),
        src_size: u32,
        dest: i32,
        dest_size: u32,
        reverse: bool,
    ) -> Option<Self> {
        let [start, end, dest] = [start, end, dest].map(i64::from);
        let (src_size, dest_size) = (i64::from(src_size), i64::from(dest_size));
        // 転送先の座標は、反転しなければsrc - start + dest、反転すればend - 1 - src + destになる。
        // それが0以上dest_size未満になるsrcの範囲を求める。
        let (visible_start, visible_end) = if reverse {
            (end + dest - dest_size, end + dest)
        } else {
            (start - dest, start - dest + dest_size)
        };
        let src = start.max(0).max(visible_start);
        let src_end = end.min(src_size).min(visible_end);
        if src >= src_end {
            return None;
        }
        let first = if reverse {
            end - 1 - src + dest
        } else {
            src - start + dest
        };
        Some(Self {
            src: usize::try_from(src).ok()?,
            dest: usize::try_from(first).ok()?,
            len: usize::try_from(src_end - src).ok()?,
            reverse,
        })
    }

    /// 転送元と転送先の座標の組。
    fn positions(self) -> impl Iterator<Item = (usize, usize)> {
        (0..self.len).map(move |index| {
            let dest = if self.reverse {
                self.dest - index
            } else {
                self.dest + index
            };
            (self.src + index, dest)
        })
    }
}

/// ディザリングのしきい値。単位は、切り捨てる範囲の16分の1。
const DITHER_TABLE: [[u64; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// 減色で切り捨てる値の扱い。
struct Shaver {
    mode: ShavedMode,
    /// 誤差拡散で、次の画素に渡す値。成分ごとに持つ。
    errors: [u64; 4],
}

impl Shaver {
    /// 成分を`width`ビットにする。`row`と`column`は、転送する範囲の中の位置。
    fn shave(
        &mut self,
        channel: usize,
        component: Component,
        width: u32,
        (row, column): (usize, usize),
    ) -> u32 {
        let (value, from) = component.quantize(width);
        let base = rescale(value, from, width);
        if from <= width {
            return base;
        }
        let mask = max_of(from - width);
        let rest = u64::from(value & mask);
        let carry = match self.mode {
            ShavedMode::None => false,
            ShavedMode::Dither => {
                let range = u64::from(mask) + 1;
                rest > range * DITHER_TABLE[row % 4][column % 4] / 16
            }
            ShavedMode::Diffuse => {
                let sum = self.errors[channel] + rest;
                self.errors[channel] = sum & u64::from(mask);
                sum > u64::from(mask)
            }
        };
        if carry && base < max_of(width) {
            base + 1
        } else {
            base
        }
    }
}

/// 赤、緑、青が`key`と同じ色か。形式にない成分は比べない。
fn matches_rgb(components: &[Option<Component>; 4], key: ColorU8) -> bool {
    components
        .iter()
        .zip(key.to_rgba())
        .take(3)
        .all(|(component, key)| component.is_none_or(|component| component.matches(key)))
}

fn matches_rgba(components: &[Option<Component>; 4], key: ColorU8) -> bool {
    matches_rgb(components, key) && components[3].is_none_or(|alpha| alpha.matches(key.a))
}

impl<S: ImageData> BaseImage<S> {
    /// 全体を、`dest`の`(x, y)`に転送します。
    ///
    /// 形式が違えば変換します。詳しくは[`blt_rect`](Self::blt_rect)を見てください。
    #[doc(alias = "BltBaseImage")]
    #[doc(alias = "BltSoftImage")]
    #[doc(alias = "BltBaseImage2")]
    pub fn blt<D: ImageDataMut>(&self, dest: &mut BaseImage<D>, x: i32, y: i32) {
        self.blt_rect(self.rect(), dest, x, y);
    }

    /// `src_rect`の部分を、`dest`の`(x, y)`に転送します。
    ///
    /// どちらかのイメージからはみ出した部分は転送しません。形式が違えば、次のように変換します。
    ///
    /// - ビット幅を減らすときは、下位を切り捨てます。
    /// - ビット幅を増やすときは、最大値が最大値になるように拡大します。
    /// - 転送元にない成分は、最大値にします。アルファなら不透明です。
    /// - パレットを持つ形式への転送では、赤、緑、青が最も近い色の番号を書きます。
    ///   パレットが完全に同じなら、番号をそのまま転送します。
    #[doc(alias = "BltBaseImage")]
    #[doc(alias = "BltSoftImage")]
    pub fn blt_rect<D: ImageDataMut>(
        &self,
        src_rect: Rect,
        dest: &mut BaseImage<D>,
        x: i32,
        y: i32,
    ) {
        self.transfer(src_rect, dest, (x, y), &ColorMatchBltOptions::default());
    }

    /// `src_rect`の部分のうち、`trans_color`と違う色の画素だけを、`dest`の`(x, y)`に転送します。
    ///
    /// 色は、転送元の形式の精度で比べます。転送元がアルファを持つ形式なら、アルファも比べます。
    /// 切り抜きと変換は、[`blt_rect`](Self::blt_rect)と同じです。
    #[doc(alias = "BltBaseImageWithTransColor")]
    #[doc(alias = "BltSoftImageWithTransColor")]
    pub fn blt_with_trans_color<D: ImageDataMut>(
        &self,
        src_rect: Rect,
        dest: &mut BaseImage<D>,
        x: i32,
        y: i32,
        trans_color: ColorU8,
    ) {
        let options = ColorMatchBltOptions {
            trans_color: Some(trans_color),
            ..Default::default()
        };
        self.transfer(src_rect, dest, (x, y), &options);
    }

    /// `src_rect`の部分を、アルファに応じて`dest`の`(x, y)`の色と混ぜます。
    ///
    /// `opacity`は、転送元の全体に掛ける不透明度です。0なら何も変えず、255なら転送元のアルファをそのまま使います。
    /// 切り抜きは、[`blt_rect`](Self::blt_rect)と同じです。
    ///
    /// # Errors
    ///
    /// `dest`が[`ColorData::ARGB8`]でなければ、[`ImageError::UnsupportedFormat`]を返します。
    #[doc(alias = "BltBaseImageWithAlphaBlend")]
    #[doc(alias = "BltSoftImageWithAlphaBlend")]
    pub fn blt_with_alpha_blend<D: ImageDataMut>(
        &self,
        src_rect: Rect,
        dest: &mut BaseImage<D>,
        x: i32,
        y: i32,
        opacity: u8,
    ) -> Result<(), ImageError> {
        if dest.color_data() != ColorData::ARGB8 {
            return Err(ImageError::UnsupportedFormat);
        }
        let Some((columns, rows)) = self.clip(src_rect, dest, (x, y), false) else {
            return Ok(());
        };
        let has_alpha = self.color_data().has_alpha();
        for (src_y, dest_y) in rows.positions() {
            for (src_x, dest_x) in columns.positions() {
                let src = self.color(src_x, src_y);
                let alpha = match (has_alpha, opacity) {
                    (_, 255) => src.a.into(),
                    (true, _) => u32::from(src.a) * u32::from(opacity) / 256,
                    (false, _) => opacity.into(),
                };
                let color = blend(src, dest.color(dest_x, dest_y), alpha);
                dest.set_components(dest_x, dest_y, Component::from_color(color));
            }
        }
        Ok(())
    }

    /// `src_rect`の部分を、`options`の設定に従って変換しながら、`dest`の`(x, y)`に転送します。
    ///
    /// 切り抜きと変換は、[`blt_rect`](Self::blt_rect)と同じです。
    ///
    /// # Errors
    ///
    /// [`AlphaSource::Mask`]のイメージに、転送する画素と同じ座標がないときは、
    /// 何も転送せずに[`ImageError::AlphaMaskTooSmall`]を返します。
    /// [`keep_pal_code`](ColorMatchBltOptions::keep_pal_code)によってマスクを使わないときは、調べません。
    #[doc(alias = "GraphColorMatchBltVer2")]
    pub fn color_match_blt<D: ImageDataMut>(
        &self,
        src_rect: Rect,
        dest: &mut BaseImage<D>,
        x: i32,
        y: i32,
        options: &ColorMatchBltOptions<'_>,
    ) -> Result<(), ImageError> {
        if !self.is_raw_copy(dest, options)
            && let AlphaSource::Mask(mask) = options.alpha
            && let Some((columns, rows)) = self.clip(src_rect, dest, (x, y), options.reverse)
            && (columns.src + columns.len > mask.width as usize
                || rows.src + rows.len > mask.height as usize)
        {
            return Err(ImageError::AlphaMaskTooSmall);
        }
        self.transfer(src_rect, dest, (x, y), options);
        Ok(())
    }

    /// 両方のイメージに収まる、列と行の範囲。
    fn clip<D: ImageData>(
        &self,
        rect: Rect,
        dest: &BaseImage<D>,
        (x, y): (i32, i32),
        reverse: bool,
    ) -> Option<(Span, Span)> {
        let columns = (rect.left, rect.right);
        let rows = (rect.top, rect.bottom);
        Some((
            Span::clip(columns, self.width, x, dest.width, reverse)?,
            Span::clip(rows, self.height, y, dest.height, false)?,
        ))
    }

    /// パレット番号や画素の値を、変換せずに転送できるか。
    fn is_raw_copy<D: ImageData>(
        &self,
        dest: &BaseImage<D>,
        options: &ColorMatchBltOptions<'_>,
    ) -> bool {
        let unchanged = matches!(options.alpha, AlphaSource::Source) && !options.alpha_only;
        match (&self.format, &dest.format) {
            (Format::Palette8 { palette: src, .. }, Format::Palette8 { palette: dest, .. }) => {
                options.keep_pal_code || (unchanged && src == dest)
            }
            _ => unchanged && self.color_data() == dest.color_data(),
        }
    }

    /// アルファマスクは、転送する範囲を覆っていなければならない。
    fn transfer<D: ImageDataMut>(
        &self,
        src_rect: Rect,
        dest: &mut BaseImage<D>,
        position: (i32, i32),
        options: &ColorMatchBltOptions<'_>,
    ) {
        let Some((columns, rows)) = self.clip(src_rect, dest, position, options.reverse) else {
            return;
        };
        let raw = self.is_raw_copy(dest, options);
        if raw && options.trans_color.is_none() && !options.reverse {
            let len = columns.len * self.pixel_byte();
            for (src_y, dest_y) in rows.positions() {
                let src = self.offset(columns.src, src_y);
                let start = dest.offset(columns.dest, dest_y);
                dest.data.as_mut()[start..start + len]
                    .copy_from_slice(&self.data.as_ref()[src..src + len]);
            }
            return;
        }
        let mut shaver = Shaver {
            mode: options.shaved_mode,
            errors: [0; 4],
        };
        for (row, (src_y, dest_y)) in rows.positions().enumerate() {
            for (column, (src_x, dest_x)) in columns.positions().enumerate() {
                let src = self.components(src_x, src_y);
                if options
                    .trans_color
                    .is_some_and(|key| matches_rgba(&src, key))
                {
                    continue;
                }
                if raw {
                    dest.pixel_mut(dest_x, dest_y)
                        .copy_from_slice(self.pixel(src_x, src_y));
                    continue;
                }
                let [r, g, b, a] = src.map(|component| component.unwrap_or(Component::MAX));
                let alpha = match options.alpha {
                    AlphaSource::Source => a,
                    AlphaSource::Mask(mask) => {
                        mask.components(src_x, src_y)[0].unwrap_or(Component::MAX)
                    }
                    AlphaSource::Red => r,
                    AlphaSource::TransColor(key) if matches_rgb(&src, key) => Component::from_u8(0),
                    AlphaSource::TransColor(_) => Component::MAX,
                };
                let components = if options.alpha_only {
                    let zero = Component::from_u8(0);
                    [zero, zero, zero, alpha]
                } else {
                    [r, g, b, alpha]
                };
                dest.set_components_shaved(
                    dest_x,
                    dest_y,
                    components,
                    |channel, component, width| {
                        shaver.shave(channel, component, width, (row, column))
                    },
                );
            }
        }
    }
}

/// 不透明度`alpha`の色`src`を、`dest`に重ねた色。
///
/// 計算の順序と切り捨ての位置は、原典の`BltBaseImageWithAlphaBlend`と同じ。
fn blend(src: ColorU8, dest: ColorU8, alpha: u32) -> ColorU8 {
    match alpha {
        0 => return dest,
        255.. => return ColorU8 { a: 255, ..src },
        _ => {}
    }
    let dest_alpha = u32::from(dest.a);
    // alpha以上255以下になる。
    let result = (256 - dest_alpha) * alpha / 256 + dest_alpha;
    // 0から256の範囲になる。
    let rate = (alpha * 256 / result) as i32;
    let mix = |src: u8, dest: u8| {
        let (src, dest) = (i32::from(src), i32::from(dest));
        // 右シフトは負の値も小さいほうへ丸める。原典の符号なしの計算と同じ結果になる。
        // 結果はsrcとdestの間に収まる。
        (((rate * (src - dest)) >> 8) + dest) as u8
    };
    ColorU8::new(
        mix(src.r, dest.r),
        mix(src.g, dest.g),
        mix(src.b, dest.b),
        result as u8,
    )
}
