//! dxrustのうち、OSに依存しない部分です。
//!
//! 利用者は通常、このクレートを直接使わず、`dxrust`が再公開する型を使います。

mod charcode;
mod error;
mod file;
pub mod math;
mod rect;

pub use charcode::{CharCodeError, CharCodeFormat, convert_string_char_code_format};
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
pub use rect::Rect;
