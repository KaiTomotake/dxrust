//! dxrustのうち、OSに依存しない部分です。
//!
//! 利用者は通常、このクレートを直接使わず、`dxrust`が再公開する型を使います。

mod error;
pub mod math;
mod rect;

pub use error::Error;
pub use rect::Rect;
