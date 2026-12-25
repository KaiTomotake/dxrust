//! アニメーションの再生と、シェイプによる変形の計算。
//!
//! - `key`: 時刻に当たるキーと、補間した値
//! - `attach`: モデルへの取り付け。フレームの対応、再生する時間、合成率
//! - `pose`: キーから求めるフレームの行列と、複数のアニメーションの合成
//! - `shape`: シェイプの強さと、頂点の変形

mod attach;
mod key;
mod pose;
mod shape;

pub(crate) use attach::match_frames;
pub use attach::{AnimPlayback, AnimPoseCache};
pub use key::{AnimKey, AnimKeySetTable, AnimKeyTimeType, AnimKeyType};
pub(crate) use key::{lerp, slerp};
pub(crate) use pose::{AnimValues, quaternion_matrix};
pub use pose::{FramePose, blend_poses};
pub use shape::{ShapeOffset, ShapeRate, ShapeRateType};
