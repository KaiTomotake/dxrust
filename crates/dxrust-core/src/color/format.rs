use super::{ColorU8, rescale};
use crate::ImageError;

/// 画素の形式です。DxLibの`COLORDATA`に当たります。
///
/// パレットの色は含みません。色は[`BaseImage`](crate::BaseImage)が持ちます。
/// `==`は、DxLibの`CmpColorData`と同じく、画素の並びが等しいかを調べます。
#[doc(alias = "COLORDATA")]
#[doc(alias = "CmpColorData")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorData {
    /// 1バイトのパレット番号。
    Palette8 {
        /// パレットのアルファを使うか。使わなければ、全ての色が不透明です。
        alpha: bool,
    },
    /// 全ての成分を、1つの整数のビットに詰めた形式。
    Packed(PackedFormat),
    /// 同じ型の成分を、赤、緑、青、アルファの順に並べた形式。
    Channels(ChannelFormat),
}

impl ColorData {
    /// 256色のパレット。アルファはありません。
    #[doc(alias = "CreatePaletteColorData")]
    #[doc(alias = "CreatePal8ColorData")]
    pub const PAL8: Self = Self::Palette8 { alpha: false };
    /// アルファ付きの256色のパレット。
    #[doc(alias = "CreatePal8ColorData")]
    pub const PAL8_ALPHA: Self = Self::Palette8 { alpha: true };
    /// 各成分が32ビット浮動小数点数の形式。並びは赤、緑、青、アルファです。
    #[doc(alias = "CreateARGBF32ColorData")]
    pub const ARGBF32: Self = Self::Channels(ChannelFormat::ARGBF32);
    /// 各成分が16ビット浮動小数点数の形式。並びは赤、緑、青、アルファです。
    #[doc(alias = "CreateARGBF16ColorData")]
    pub const ARGBF16: Self = Self::Channels(ChannelFormat::ARGBF16);
    /// [`PackedFormat::XRGB8`]の形式。
    #[doc(alias = "CreateXRGB8ColorData")]
    pub const XRGB8: Self = Self::Packed(PackedFormat::XRGB8);
    /// [`PackedFormat::ARGB8`]の形式。
    #[doc(alias = "CreateARGB8ColorData")]
    pub const ARGB8: Self = Self::Packed(PackedFormat::ARGB8);
    /// [`PackedFormat::RGBA8`]の形式。
    #[doc(alias = "CreateRGBA8ColorData")]
    pub const RGBA8: Self = Self::Packed(PackedFormat::RGBA8);
    /// [`PackedFormat::ABGR8`]の形式。
    #[doc(alias = "CreateABGR8ColorData")]
    pub const ABGR8: Self = Self::Packed(PackedFormat::ABGR8);
    /// [`PackedFormat::BGRA8`]の形式。
    #[doc(alias = "CreateBGRA8ColorData")]
    pub const BGRA8: Self = Self::Packed(PackedFormat::BGRA8);
    /// [`PackedFormat::RGB8`]の形式。
    #[doc(alias = "CreateFullColorData")]
    pub const RGB8: Self = Self::Packed(PackedFormat::RGB8);
    /// [`PackedFormat::BGR8`]の形式。
    #[doc(alias = "CreateBGR8ColorData")]
    pub const BGR8: Self = Self::Packed(PackedFormat::BGR8);
    /// [`PackedFormat::ARGB4`]の形式。
    #[doc(alias = "CreateARGB4ColorData")]
    pub const ARGB4: Self = Self::Packed(PackedFormat::ARGB4);
    /// [`PackedFormat::A1R5G5B5`]の形式。
    #[doc(alias = "CreateA1R5G5B5ColorData")]
    pub const A1R5G5B5: Self = Self::Packed(PackedFormat::A1R5G5B5);
    /// [`PackedFormat::X1R5G5B5`]の形式。
    #[doc(alias = "CreateX1R5G5B5ColorData")]
    pub const X1R5G5B5: Self = Self::Packed(PackedFormat::X1R5G5B5);
    /// [`PackedFormat::R5G5B5A1`]の形式。
    #[doc(alias = "CreateR5G5B5A1ColorData")]
    pub const R5G5B5A1: Self = Self::Packed(PackedFormat::R5G5B5A1);
    /// [`PackedFormat::R5G6B5`]の形式。
    #[doc(alias = "CreateR5G6B5ColorData")]
    pub const R5G6B5: Self = Self::Packed(PackedFormat::R5G6B5);

    /// 1画素のバイト数を返します。
    pub const fn pixel_byte(self) -> usize {
        match self {
            Self::Palette8 { .. } => 1,
            Self::Packed(format) => format.pixel_byte(),
            Self::Channels(format) => format.pixel_byte(),
        }
    }

    /// アルファを持つ形式かを返します。
    #[doc(alias = "CheckAlphaSoftImage")]
    pub const fn has_alpha(self) -> bool {
        match self {
            Self::Palette8 { alpha } => alpha,
            Self::Packed(format) => format.alpha_mask() != 0,
            Self::Channels(format) => format.channel_num() == 4,
        }
    }
}

impl From<PackedFormat> for ColorData {
    fn from(format: PackedFormat) -> Self {
        Self::Packed(format)
    }
}

impl From<ChannelFormat> for ColorData {
    fn from(format: ChannelFormat) -> Self {
        Self::Channels(format)
    }
}

/// 全ての成分を、1つの整数のビットに詰めた画素の形式です。
///
/// 整数は、下位のバイトから順にメモリに置きます。使わないビットには1を書きます。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PackedFormat {
    color_bit_depth: u8,
    /// 赤、緑、青、アルファのマスク。
    masks: [u32; 4],
}

impl PackedFormat {
    /// `0xXXRRGGBB`。最上位の8ビットは使いません。
    pub const XRGB8: Self = Self::known(32, [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0]);
    /// `0xAARRGGBB`。
    pub const ARGB8: Self = Self::known(32, [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0xff00_0000]);
    /// `0xRRGGBBAA`。
    pub const RGBA8: Self = Self::known(32, [0xff00_0000, 0x00ff_0000, 0x0000_ff00, 0x0000_00ff]);
    /// `0xAABBGGRR`。
    pub const ABGR8: Self = Self::known(32, [0x0000_00ff, 0x0000_ff00, 0x00ff_0000, 0xff00_0000]);
    /// `0xBBGGRRAA`。
    pub const BGRA8: Self = Self::known(32, [0x0000_ff00, 0x00ff_0000, 0xff00_0000, 0x0000_00ff]);
    /// 24ビットの`0xRRGGBB`。
    pub const RGB8: Self = Self::known(24, [0xff_0000, 0x00_ff00, 0x00_00ff, 0]);
    /// 24ビットの`0xBBGGRR`。
    pub const BGR8: Self = Self::known(24, [0x00_00ff, 0x00_ff00, 0xff_0000, 0]);
    /// 上位からアルファ、赤、緑、青が4ビットずつ。
    pub const ARGB4: Self = Self::known(16, [0x0f00, 0x00f0, 0x000f, 0xf000]);
    /// 上位からアルファが1ビット、赤、緑、青が5ビットずつ。
    pub const A1R5G5B5: Self = Self::known(16, [0x7c00, 0x03e0, 0x001f, 0x8000]);
    /// 上位の1ビットは使わず、赤、緑、青が5ビットずつ。
    pub const X1R5G5B5: Self = Self::known(16, [0x7c00, 0x03e0, 0x001f, 0]);
    /// 上位から赤、緑、青が5ビットずつ、アルファが1ビット。
    pub const R5G5B5A1: Self = Self::known(16, [0xf800, 0x07c0, 0x003e, 0x0001]);
    /// 上位から赤が5ビット、緑が6ビット、青が5ビット。
    pub const R5G6B5: Self = Self::known(16, [0xf800, 0x07e0, 0x001f, 0]);

    const fn known(color_bit_depth: u8, masks: [u32; 4]) -> Self {
        Self {
            color_bit_depth,
            masks,
        }
    }

    /// 1画素のビット数と、各成分のマスクを指定して作ります。
    ///
    /// ない成分のマスクは0にします。ない成分は、読み取るときに最大値とみなします。
    /// どの成分にも使わないビットは、自動で求めます。
    ///
    /// # Errors
    ///
    /// 次の場合は[`ImageError::InvalidMask`]を返します。
    ///
    /// - `color_bit_depth`が16、24、32のどれでもない
    /// - 1つのマスクの中で、ビットが連続していない
    /// - マスクが互いに重なるか、`color_bit_depth`に収まらない
    /// - 全てのマスクが0
    #[doc(alias = "CreateColorData")]
    #[doc(alias = "SetColorDataNoneMask")]
    pub fn new(
        color_bit_depth: u8,
        red_mask: u32,
        green_mask: u32,
        blue_mask: u32,
        alpha_mask: u32,
    ) -> Result<Self, ImageError> {
        let masks = [red_mask, green_mask, blue_mask, alpha_mask];
        let format = Self::known(color_bit_depth, masks);
        if !matches!(color_bit_depth, 16 | 24 | 32) {
            return Err(ImageError::InvalidMask);
        }
        let mut used = !format.valid_bits();
        for mask in masks {
            let contiguous =
                mask.leading_zeros() + mask.count_ones() + mask.trailing_zeros() == 32 || mask == 0;
            if !contiguous || used & mask != 0 {
                return Err(ImageError::InvalidMask);
            }
            used |= mask;
        }
        if masks == [0; 4] {
            return Err(ImageError::InvalidMask);
        }
        Ok(format)
    }

    /// 1画素のビット数を返します。
    pub const fn color_bit_depth(self) -> u8 {
        self.color_bit_depth
    }

    /// 1画素のバイト数を返します。
    pub const fn pixel_byte(self) -> usize {
        self.color_bit_depth as usize / 8
    }

    /// 赤のマスクを返します。
    pub const fn red_mask(self) -> u32 {
        self.masks[0]
    }

    /// 緑のマスクを返します。
    pub const fn green_mask(self) -> u32 {
        self.masks[1]
    }

    /// 青のマスクを返します。
    pub const fn blue_mask(self) -> u32 {
        self.masks[2]
    }

    /// アルファのマスクを返します。
    pub const fn alpha_mask(self) -> u32 {
        self.masks[3]
    }

    /// どの成分にも使わないビットのマスクを返します。
    pub const fn none_mask(self) -> u32 {
        let [r, g, b, a] = self.masks;
        self.valid_bits() & !(r | g | b | a)
    }

    const fn valid_bits(self) -> u32 {
        super::max_of(self.color_bit_depth as u32)
    }

    /// 色を、この形式の値にします。
    ///
    /// 8ビットより狭い成分は、下位を切り捨てます。使わないビットは1にします。
    #[doc(alias = "GetColor3")]
    pub fn encode(self, color: ColorU8) -> u32 {
        let rgba = color.to_rgba();
        self.join(|channel, width| rescale(rgba[channel].into(), 8, width))
    }

    /// この形式の値を、色にします。
    ///
    /// 8ビットより狭い成分は、最大値が255になるように拡大します。ない成分は255にします。
    #[doc(alias = "GetColor5")]
    pub fn decode(self, code: u32) -> ColorU8 {
        ColorU8::from_rgba(std::array::from_fn(|channel| {
            self.split(code, channel)
                .map_or(255, |(value, width)| rescale(value, width, 8) as u8)
        }))
    }

    /// この形式の値`code`を、別の形式`dest`の値に変換します。
    ///
    /// ない成分は、最大値とみなします。
    #[doc(alias = "GetColor4")]
    pub fn convert(self, code: u32, dest: Self) -> u32 {
        dest.join(|channel, width| {
            let (value, from) = self.split(code, channel).unwrap_or((1, 1));
            rescale(value, from, width)
        })
    }

    /// `channel`番目の成分の値と、ビット幅を取り出す。ない成分は`None`。
    pub(crate) fn split(self, code: u32, channel: usize) -> Option<(u32, u32)> {
        let mask = self.masks[channel];
        (mask != 0).then(|| ((code & mask) >> mask.trailing_zeros(), mask.count_ones()))
    }

    /// 成分の番号とビット幅から値を求める関数を使って、1画素の値を作る。
    pub(crate) fn join(self, mut value: impl FnMut(usize, u32) -> u32) -> u32 {
        let mut code = self.none_mask();
        for (channel, mask) in self.masks.into_iter().enumerate() {
            if mask != 0 {
                code |= value(channel, mask.count_ones()) << mask.trailing_zeros();
            }
        }
        code
    }
}

/// [`ChannelFormat`]の1つの成分の型です。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChannelType {
    /// 8ビットの符号なし整数。255が最大の明るさです。
    U8,
    /// 16ビットの符号なし整数。65535が最大の明るさです。
    U16,
    /// 16ビットの浮動小数点数。1.0が最大の明るさです。
    F16,
    /// 32ビットの浮動小数点数。1.0が最大の明るさです。
    F32,
}

impl ChannelType {
    /// 1つの成分のバイト数を返します。
    pub const fn byte(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::U16 | Self::F16 => 2,
            Self::F32 => 4,
        }
    }
}

/// 同じ型の成分を並べた画素の形式です。
///
/// 並びは赤、緑、青、アルファの順です。数が4より少なければ、後ろの成分がありません。
/// ない成分は、読み取るときに最大値とみなします。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChannelFormat {
    channel_num: u8,
    channel_type: ChannelType,
}

impl ChannelFormat {
    const ARGBF32: Self = Self {
        channel_num: 4,
        channel_type: ChannelType::F32,
    };
    const ARGBF16: Self = Self {
        channel_num: 4,
        channel_type: ChannelType::F16,
    };

    /// 成分の数と型を指定して作ります。
    ///
    /// # Errors
    ///
    /// `channel_num`が1から4の範囲になければ、[`ImageError::InvalidChannelNum`]を返します。
    #[doc(alias = "CreateColorData")]
    pub const fn new(channel_num: u8, channel_type: ChannelType) -> Result<Self, ImageError> {
        match channel_num {
            1..=4 => Ok(Self {
                channel_num,
                channel_type,
            }),
            _ => Err(ImageError::InvalidChannelNum(channel_num)),
        }
    }

    /// 成分の数を返します。
    pub const fn channel_num(self) -> u8 {
        self.channel_num
    }

    /// 成分の型を返します。
    pub const fn channel_type(self) -> ChannelType {
        self.channel_type
    }

    /// 1画素のバイト数を返します。
    pub const fn pixel_byte(self) -> usize {
        self.channel_num as usize * self.channel_type.byte()
    }
}
