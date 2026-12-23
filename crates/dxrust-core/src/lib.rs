//! dxrustのうち、OSに依存しない部分です。
//!
//! 利用者は通常、このクレートを直接使わず、`dxrust`が再公開する型を使います。

mod color;
mod error;
mod image;
mod rect;

pub use color::{
    ChannelFormat,
    ChannelType,
    ColorData,
    ColorF,
    ColorU8,
    PackedFormat,
    Palette,
    get_color,
};
pub use error::Error;
pub use image::{
    AlphaSource,
    BaseImage,
    BaseImageMut,
    BaseImageRef,
    ColorMatchBltOptions,
    CompressedFormat,
    ImageData,
    ImageDataMut,
    ImageError,
    PixelAlpha,
    ShavedMode,
    TextureFormat,
    TextureImage,
};
pub use rect::Rect;
