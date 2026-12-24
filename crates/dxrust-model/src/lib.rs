//! dxrustの3Dモデルのうち、OSに依存しない部分です。
//!
//! 利用者は通常、このクレートを直接使わず、`dxrust`が再公開する型を使います。
//!
//! - [`ModelData`][]: 全ての形式に共通する、読み込んだ後のモデルの構造
//! - [`load_mv1`]、[`save_mv1`]: MV1ファイルの読み書き
//! - [`SourceMesh`][]: MV1以外の形式と頂点データから、[`ModelData`]のメッシュを作るための入力

mod error;
mod model;
mod mv1;
mod options;

pub use error::ModelError;
pub use model::*;
pub use mv1::{SaveMv1Options, SaveMv1Type, load_mv1, save_mv1};
pub use options::{LoadModelOptions, PmdPmxAnimationFpsMode};
