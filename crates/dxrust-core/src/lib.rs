//! dxrustのうち、OSに依存しない部分です。
//!
//! 利用者は通常、このクレートを直接使わず、`dxrust`が再公開する型を使います。

mod charcode;
mod color;
mod error;
mod file;
pub mod geometry;
mod image;
pub mod math;
mod private_profile;
mod random;
mod rect;

pub use charcode::{CharCodeError, CharCodeFormat, convert_string_char_code_format};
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
pub use file::{
    FileError,
    FileInfo,
    FileIoError,
    FileRead,
    FileReadTask,
    FindIterator,
    ScanfArg,
    Stream,
    StreamFunction,
    convert_full_path,
};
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
pub use private_profile::PrivateProfile;
pub use random::RandHandle;
pub use rect::Rect;
