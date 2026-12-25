//! フォントの作成の設定。

use windows::Win32::Graphics::Gdi::{
    ANSI_CHARSET,
    CHINESEBIG5_CHARSET,
    DEFAULT_CHARSET,
    FONT_CHARSET,
    GB2312_CHARSET,
    HANGEUL_CHARSET,
    SHIFTJIS_CHARSET,
};

use super::{enumerate::to_face_name, raster::Scale};
use crate::{CoreError, GraphColorBitDepth};

/// 文字の大きさの上限。
///
/// 原典のキャッシュに使うテクスチャの大きさの上限が8192で、幅の広い文字はその2倍ほどになることによる。
const MAX_FONT_SIZE: u32 = 4096;

/// アンチエイリアスの倍率を掛けた大きさの、補正をする前の値の上限。
///
/// GDIは、字形の座標と幅を16ビットの整数で扱うので、32768画素以上では、正しい字形が得られない。
/// 幅が大きさの2倍までの文字を扱えるように、半分にする。
const MAX_SCALED_SIZE: u32 = 16384;

/// 太さの上限。
const MAX_THICKNESS: u32 = 10;

pub(super) const INVALID_NAME: CoreError = CoreError::invalid_argument(
    "name",
    "フォントの名前は、ヌル文字を含まない、UTF-16で1文字から31文字にしてください",
);

/// 字形の描き方です。DxLibの`DX_FONTTYPE_…`に当たります。縁の有無は[`FontOptions::edge_size`]で決めます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[doc(alias = "DX_FONTTYPE_EDGE")]
pub enum FontType {
    /// 画素ごとに、塗るか塗らないかの2段階で描きます。
    #[default]
    #[doc(alias = "DX_FONTTYPE_NORMAL")]
    Normal,
    /// 縁を滑らかにします。
    #[doc(alias = "DX_FONTTYPE_ANTIALIASING")]
    #[doc(alias = "DX_FONTTYPE_ANTIALIASING_EDGE")]
    AntiAliasing,
    /// 縦横4倍の大きさで描いてから縮め、縁を滑らかにします。
    #[doc(alias = "DX_FONTTYPE_ANTIALIASING_4X4")]
    #[doc(alias = "DX_FONTTYPE_ANTIALIASING_EDGE_4X4")]
    AntiAliasing4x4,
    /// 縦横8倍の大きさで描いてから縮め、縁を滑らかにします。
    #[doc(alias = "DX_FONTTYPE_ANTIALIASING_8X8")]
    #[doc(alias = "DX_FONTTYPE_ANTIALIASING_EDGE_8X8")]
    AntiAliasing8x8,
    /// 縦横16倍の大きさで描いてから縮め、縁を滑らかにします。
    #[doc(alias = "DX_FONTTYPE_ANTIALIASING_16X16")]
    #[doc(alias = "DX_FONTTYPE_ANTIALIASING_EDGE_16X16")]
    AntiAliasing16x16,
}

impl FontType {
    pub(super) fn scale(self) -> Scale {
        match self {
            Self::Normal | Self::AntiAliasing => Scale::X1,
            Self::AntiAliasing4x4 => Scale::X4,
            Self::AntiAliasing8x8 => Scale::X8,
            Self::AntiAliasing16x16 => Scale::X16,
        }
    }
}

/// フォントの文字セットです。DxLibの`DX_CHARSET_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CharSet {
    /// 区別しません。
    #[default]
    #[doc(alias = "DX_CHARSET_DEFAULT")]
    #[doc(alias = "DX_CHARSET_UTF8")]
    Default,
    /// 日本語。
    #[doc(alias = "DX_CHARSET_SHFTJIS")]
    ShiftJis,
    /// ハングル。
    #[doc(alias = "DX_CHARSET_HANGEUL")]
    Hangeul,
    /// 繁体字中国語。
    #[doc(alias = "DX_CHARSET_BIG5")]
    Big5,
    /// 簡体字中国語。
    #[doc(alias = "DX_CHARSET_GB2312")]
    Gb2312,
    /// 西ヨーロッパの言語。
    #[doc(alias = "DX_CHARSET_WINDOWS_1252")]
    #[doc(alias = "DX_CHARSET_ISO_IEC_8859_15")]
    WesternEuropean,
}

impl CharSet {
    pub(super) const fn to_gdi(self) -> FONT_CHARSET {
        match self {
            Self::Default => DEFAULT_CHARSET,
            Self::ShiftJis => SHIFTJIS_CHARSET,
            Self::Hangeul => HANGEUL_CHARSET,
            Self::Big5 => CHINESEBIG5_CHARSET,
            Self::Gb2312 => GB2312_CHARSET,
            Self::WesternEuropean => ANSI_CHARSET,
        }
    }
}

/// フォントデータファイルに保存する、字形の画像の1画素のビット数です。DxLibの`DX_FONTIMAGE_BIT_…`に当たります。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FontImageBitDepth {
    /// 1ビット。塗るか塗らないかの2段階です。[`FontType::Normal`]の字形になります。
    #[doc(alias = "DX_FONTIMAGE_BIT_1")]
    Bit1,
    /// 4ビット。濃さは16段階です。
    #[doc(alias = "DX_FONTIMAGE_BIT_4")]
    Bit4,
    /// 8ビット。濃さは256段階です。既定値です。
    #[default]
    #[doc(alias = "DX_FONTIMAGE_BIT_8")]
    Bit8,
}

/// 縁のある文字の、どの部分を描くかです。[`Dx::set_font_only_draw_type`](crate::Dx::set_font_only_draw_type)に渡します。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FontDrawType {
    /// 本体と縁の両方。
    #[default]
    Both,
    /// 本体だけ。
    BodyOnly,
    /// 縁だけ。
    EdgeOnly,
}

/// フォントの作成の設定です。`CreateFontToHandle`の引数と、`SetFontCache…`などの大域的な設定に当たります。
///
/// [`Dx::create_font_to_handle`](crate::Dx::create_font_to_handle)に渡します。
///
/// ```no_run
/// # fn example(dx: &dxrust::Dx) -> Result<(), dxrust::Error> {
/// use dxrust::{FontOptions, FontType};
///
/// let font = dx.create_font_to_handle(&FontOptions {
///     name: Some("Yu Gothic".into()),
///     size: 32,
///     font_type: FontType::AntiAliasing4x4,
///     edge_size: 2,
///     ..Default::default()
/// })?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[doc(alias = "SetFontCacheToTextureFlag")]
#[doc(alias = "SetFontChacheToTextureFlag")]
pub struct FontOptions {
    /// フォントの名前。UTF-16で31文字までです。既定値は`None`です。
    ///
    /// `None`なら、`MS Gothic`(`ＭＳ ゴシック`)、`BIZ UDGothic`、`Yu Gothic`、`Meiryo`の順に探し、
    /// 最初に見つかったものを使います。どれもなければ、Windowsが選んだものを使います。
    ///
    /// 指定した名前のフォントがなければ、Windowsが選んだものを使います。`Error`にはなりません。
    /// 使われたフォントの名前は、[`Dx::font_name_to_handle`](crate::Dx::font_name_to_handle)で、
    /// フォントがあるかは、[`check_font_name`](crate::check_font_name)で調べられます。
    pub name: Option<String>,
    /// 文字の大きさ(画素)。1から4096までです。既定値は16です。
    ///
    /// [`FontType::AntiAliasing8x8`]では2048まで、[`FontType::AntiAliasing16x16`]では1024までです。
    pub size: u32,
    /// 文字の太さ。0から10までで、大きいほど太くなります。既定値は6です。
    ///
    /// 0なら、フォントの標準の太さになります。
    pub thickness: u32,
    /// 字形の描き方。既定値は[`FontType::Normal`]です。
    pub font_type: FontType,
    /// 縁の太さ(画素)。0(既定値)なら、縁を付けません。
    ///
    /// 字形を作る時間は、文字の面積と縁の面積の積に比例します。
    pub edge_size: u8,
    /// `true`なら、斜体にします。既定値は`false`です。
    pub italic: bool,
    /// 文字セット。既定値は`None`です。
    ///
    /// `None`なら、フォントが対応していれば[`CharSet::ShiftJis`]に、対応していなければ[`CharSet::Default`]にします。
    /// 指定した文字セットに対応していないフォントを使おうとすると、Windowsが別のフォントを選ぶことがあります。
    pub char_set: Option<CharSet>,
    /// `true`(既定値)なら、行間の余白を除いた文字の高さが`size`になるように、文字を大きくします。
    /// `false`なら、余白を含めた高さを`size`にします。`SetFontUseAdjustSizeFlag`に当たります。
    #[doc(alias = "SetFontUseAdjustSizeFlag")]
    #[doc(alias = "GetFontUseAdjustSizeFlag")]
    pub adjust_size: bool,
    /// 字形を保存しておく文字の数。`SetFontCacheCharNum`に当たります。
    ///
    /// `None`(既定値)なら、文字の大きさと画面の大きさから決めます。上限は2024です。大きい文字では、さらに少なくなります。
    /// 保存できる数を超えると、古いものから捨てます。
    /// 実際の数は、[`Dx::font_max_cache_char_num_to_handle`](crate::Dx::font_max_cache_char_num_to_handle)で得られます。
    #[doc(alias = "SetFontCacheCharNum")]
    #[doc(alias = "GetFontCacheCharNum")]
    pub cache_char_num: Option<u32>,
    /// 滑らかにした字形の、1画素のビット数。`SetFontCacheTextureColorBitDepth`に当たります。
    ///
    /// 既定値は[`GraphColorBitDepth::Bit32`]です。[`GraphColorBitDepth::Bit16`]なら、使うメモリは半分になりますが、
    /// 濃さは16段階になります。[`FontType::Normal`]の字形は、必ず16ビットになります。
    #[doc(alias = "SetFontCacheTextureColorBitDepth")]
    #[doc(alias = "GetFontCacheTextureColorBitDepth")]
    pub cache_color_bit_depth: GraphColorBitDepth,
    /// `true`なら、字形の色に、あらかじめアルファを掛けます。`BlendMode::Pma…`で描くためのものです。
    /// `SetFontCacheUsePremulAlphaFlag`に当たります。既定値は`false`です。
    #[doc(alias = "SetFontCacheUsePremulAlphaFlag")]
    #[doc(alias = "GetFontCacheUsePremulAlphaFlag")]
    pub premul_alpha: bool,
}

impl Default for FontOptions {
    fn default() -> Self {
        Self {
            name: None,
            size: 16,
            thickness: 6,
            font_type: FontType::default(),
            edge_size: 0,
            italic: false,
            char_set: None,
            adjust_size: true,
            cache_char_num: None,
            cache_color_bit_depth: GraphColorBitDepth::default(),
            premul_alpha: false,
        }
    }
}

impl FontOptions {
    pub(crate) fn validate(&self) -> Result<(), CoreError> {
        if let Some(name) = &self.name
            && (name.is_empty() || to_face_name(name).is_none())
        {
            return Err(INVALID_NAME);
        }
        if !(1..=MAX_FONT_SIZE).contains(&self.size) {
            return Err(CoreError::invalid_argument(
                "size",
                "文字の大きさは、1から4096の範囲にしてください",
            ));
        }
        if self.size * self.font_type.scale().size() as u32 > MAX_SCALED_SIZE {
            return Err(CoreError::invalid_argument(
                "size",
                "文字の大きさは、8×8倍のアンチエイリアスでは2048以下、16×16倍では1024以下にしてください",
            ));
        }
        if self.thickness > MAX_THICKNESS {
            return Err(CoreError::invalid_argument(
                "thickness",
                "文字の太さは、0から10の範囲にしてください",
            ));
        }
        if self.cache_char_num == Some(0) {
            return Err(invalid_cache_char_num());
        }
        Ok(())
    }
}

/// フォントデータファイルを読み込むときの設定です。[`Dx::load_font_data_to_handle`](crate::Dx::load_font_data_to_handle)などに渡します。
///
/// 文字の大きさなどは、ファイルを作るときに決まるため、変えられません。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct FontDataOptions {
    /// 縁の太さ(画素)。[`FontOptions::edge_size`]と同じです。既定値は0です。
    #[doc(alias = "EdgeSize")]
    pub edge_size: u8,
    /// 字形を保存しておく文字の数。[`FontOptions::cache_char_num`]と同じです。既定値は`None`です。
    pub cache_char_num: Option<u32>,
    /// 滑らかにした字形の、1画素のビット数。[`FontOptions::cache_color_bit_depth`]と同じです。
    pub cache_color_bit_depth: GraphColorBitDepth,
    /// 字形の色に、あらかじめアルファを掛けるか。[`FontOptions::premul_alpha`]と同じです。既定値は`false`です。
    pub premul_alpha: bool,
}

/// 作るフォントデータファイルの設定です。[`Dx::create_font_data_file`](crate::Dx::create_font_data_file)に渡します。
///
/// 範囲と意味は、[`FontOptions`]の同じ名前の項目と同じです。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontDataFileOptions {
    /// フォントの名前。既定値は`None`です。
    pub name: Option<String>,
    /// 文字の大きさ(画素)。1から4096までです。[`FontImageBitDepth::Bit1`]でなければ、2048までです。既定値は16です。
    pub size: u32,
    /// 字形の画像の、1画素のビット数。既定値は[`FontImageBitDepth::Bit8`]です。
    ///
    /// 画像でできたフォントでは、必ず[`FontImageBitDepth::Bit1`]になります。
    #[doc(alias = "BitDepth")]
    pub bit_depth: FontImageBitDepth,
    /// 文字の太さ。0から10までです。既定値は6です。
    #[doc(alias = "Thick")]
    pub thickness: u32,
    /// `true`なら、斜体にします。既定値は`false`です。
    pub italic: bool,
    /// 文字セット。既定値は`None`です。
    pub char_set: Option<CharSet>,
    /// 行間の余白を除いた文字の高さを、`size`に合わせるか。既定値は`true`です。
    pub adjust_size: bool,
}

impl Default for FontDataFileOptions {
    fn default() -> Self {
        let FontOptions {
            name,
            size,
            thickness,
            italic,
            char_set,
            adjust_size,
            ..
        } = FontOptions::default();
        Self {
            name,
            size,
            bit_depth: FontImageBitDepth::default(),
            thickness,
            italic,
            char_set,
            adjust_size,
        }
    }
}

impl FontDataFileOptions {
    /// 書き出す字形を作るための、フォントの設定。
    pub(super) fn to_font_options(&self) -> FontOptions {
        FontOptions {
            name: self.name.clone(),
            size: self.size,
            thickness: self.thickness,
            font_type: match self.bit_depth {
                FontImageBitDepth::Bit1 => FontType::Normal,
                FontImageBitDepth::Bit4 | FontImageBitDepth::Bit8 => FontType::AntiAliasing8x8,
            },
            italic: self.italic,
            char_set: self.char_set,
            adjust_size: self.adjust_size,
            cache_color_bit_depth: GraphColorBitDepth::Bit32,
            ..Default::default()
        }
    }
}

const fn invalid_cache_char_num() -> CoreError {
    CoreError::invalid_argument(
        "cache_char_num",
        "字形を保存しておく文字の数は、1以上にしてください",
    )
}

impl FontDataOptions {
    pub(super) fn validate(&self) -> Result<(), CoreError> {
        if self.cache_char_num == Some(0) {
            return Err(invalid_cache_char_num());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 文字セットをgdiの値にする() {
        // Windows SDKの`wingdi.h`の値。
        for (char_set, expected) in [
            (CharSet::Default, 1),
            (CharSet::ShiftJis, 128),
            (CharSet::Hangeul, 129),
            (CharSet::Big5, 136),
            (CharSet::Gb2312, 134),
            (CharSet::WesternEuropean, 0),
        ] {
            assert_eq!(char_set.to_gdi().0, expected, "{char_set:?}");
        }
    }

    #[test]
    fn 倍率を掛けた大きさの上限を調べる() {
        for (font_type, max) in [
            (FontType::Normal, 4096),
            (FontType::AntiAliasing, 4096),
            (FontType::AntiAliasing4x4, 4096),
            (FontType::AntiAliasing8x8, 2048),
            (FontType::AntiAliasing16x16, 1024),
        ] {
            let validate = |size| {
                FontOptions {
                    size,
                    font_type,
                    ..Default::default()
                }
                .validate()
            };
            assert!(validate(max).is_ok(), "{font_type:?}");
            assert!(validate(max + 1).is_err(), "{font_type:?}");
            assert!(validate(u32::MAX).is_err(), "{font_type:?}");
        }
    }
}
