//! dxrustのうち、OSに依存しない部分です。
//!
//! 利用者は通常、このクレートを直接使わず、`dxrust`が再公開する型を使います。

mod charcode;
mod error;
pub mod math;
mod private_profile;
mod random;
mod rect;

pub use charcode::{CharCodeError, CharCodeFormat, convert_string_char_code_format};
pub use error::Error;
pub use private_profile::PrivateProfile;
pub use random::RandHandle;
pub use rect::Rect;
