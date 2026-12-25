//! dxrustのうち、画像や音声などのファイル形式を読み書きする部分です。OSに依存しません。
//!
//! 利用者は通常、このクレートを直接使わず、`dxrust`が再公開する型を使います。

pub mod id3;
pub mod image;
mod ogg;
pub mod theora;
pub mod vorbis;
