//! dxrustの3Dモデルのうち、OSに依存しない部分です。
//!
//! 利用者は通常、このクレートを直接使わず、`dxrust`が再公開する型を使います。
//!
//! - [`ModelData`][]: 全ての形式に共通する、読み込んだ後のモデルの構造
//! - [`load_mv1`]、[`save_mv1`]: MV1ファイルの読み書き
//! - [`load_pmd`]、[`load_pmx`]、[`load_vmd`]: PMDファイル、PMXファイル、VMDファイルの読み込み
//! - [`load_mqo`][]: MQOファイルとMQOZファイルの読み込み
//! - [`load_x`]、[`save_x`]: Xファイルの読み書き
//! - [`AnimPlayback`][]: モデルに取り付けたアニメーションの再生
//! - [`ReferenceMesh`]、[`Collision`][]: 動かした後の頂点と三角形、三角形との当たり判定
//! - [`ModelPhysics`][]: モデルの物理演算
//! - [`SourceModel`][]: MV1以外の形式と頂点データから、[`ModelData`]を作るための入力

mod animation;
mod collision;
mod error;
mod loader;
mod model;
mod mv1;
mod options;
mod physics;
mod reference_mesh;
mod rigid;
mod saver;

pub use animation::{
    AnimKey,
    AnimKeySetTable,
    AnimKeyTimeType,
    AnimKeyType,
    AnimPlayback,
    AnimPoseCache,
    FramePose,
    ShapeOffset,
    ShapeRate,
    ShapeRateType,
    blend_poses,
};
pub use collision::{Collision, ModelCollHit, ModelCollPoly};
pub use error::ModelError;
pub use loader::{
    ModelFormat,
    VmdGravity,
    VmdMotion,
    load_mqo,
    load_pmd,
    load_pmx,
    load_vmd,
    load_x,
};
pub use model::*;
pub use mv1::{SaveMv1Options, SaveMv1Type, load_mv1, save_mv1};
pub use options::{
    DisablePhysicsNameWordMode,
    LoadModelOptions,
    PhysicsCalcPrecision,
    PmdPmxAnimationFpsMode,
    UsePhysicsMode,
};
pub use physics::ModelPhysics;
pub use reference_mesh::{
    ModelPart,
    RefPolygon,
    RefVertex,
    RefVertexAttribute,
    ReferenceMesh,
    ReferencePose,
    blend_bones,
};
pub use saver::{SaveXOptions, save_x};
